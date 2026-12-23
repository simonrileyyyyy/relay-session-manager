# Relay Session Manager

A clean desktop app for running many Claude Code sessions at once, and reading them as chats instead of raw terminals.

> Relay is an independent project. It is not made by or affiliated with Anthropic.

![Relay showing a Claude Code session as a chat](docs/media/chat.png)

> **New in 0.3:** on Windows, Relay is now written completely in Rust, interface included. No web page inside, so it is lighter and opens faster. Mac and Linux stay on 0.2.2 for now. The pictures below show 0.2; the Windows version looks almost the same, but does not have everything yet: video plays in your own player, and the interface size setting and compact side bars are missing.

## See it work

Start a session from the **+** menu, type what you want, and answer Claude's questions with a click. Nothing to type in a terminal.

![Starting a session, sending a message and approving Claude's requests](docs/media/chat.gif)

**Code view:** chat, editor and files side by side. Turn on **Follow Claude** and each file opens as Claude edits it, with the change highlighted. Keep or undo each change, or all of them at once, and edit files yourself.

![Claude editing a stylesheet while the editor follows along, then Keep all](docs/media/code.gif)

Make the sessions sidebar **compact** to give the chat more room. Hover the strip to open it; it folds back when you leave, or click the arrow to keep it open.

![The compact sessions strip opening on hover and folding back](docs/media/sidebar.gif)

Switch model, effort and mode from the message box, flip between the chat and the raw terminal, and manage sessions with a right-click.

![Model, effort and mode menus, a session's right-click menu, and the chat and terminal switch](docs/media/menus.gif)

**Projects** keep one piece of work together: notes Claude reads at the start of every chat, a checklist, and the chats working on it.

![Creating a project, adding notes and a checklist](docs/media/project.gif)

Dark, dark grey, grey or light, with six accent colours or your own.

![The same window in Dark, Dark grey, Grey and Light](docs/media/themes.gif)

| Terminal view | Settings |
| --- | --- |
| ![The same session in the terminal view](docs/media/terminal.png) | ![Settings: model, effort, permissions, Remote Control and reading options](docs/media/settings.png) |

## What it does

- **Every session in one window.** Sessions from every folder, grouped by folder, with live status: working, waiting for you, idle.
- **Chat view.** Each session reads like a conversation: your messages, Claude's replies, folded tool steps, inline pictures and videos. Switch to the terminal view at any time.
- **Answer Claude in place.** Permission prompts, questions and folder trust show as cards with buttons.
- **A real message box.** Select, copy, paste, undo, attach photos and files. Messages show the moment you send them, faded until Claude picks them up.
- **Code view.** Files, an editor with tabs and your chat side by side. Follow Claude's edits live, review each change, Keep or Undo it, and search file names and text inside files from one box.
- **Model, effort and mode** per session, switched from the message box without typing commands.
- **Usage limits** with reset times for the 5-hour, weekly and Fable limits.
- **Projects:** one piece of work in one place: notes Claude reads, a checklist, and the chats working on it.
- **Folders:** pin, archive, drag sessions between folders, delete a folder's sessions (to the Recycle Bin / Trash, after two confirmations).
- **Side bars your way:** the sessions sidebar and the Code view's files column can each be Full, Compact or Hidden (Ctrl+B, Ctrl+Alt+B).
- **Remote Control** toggle for continuing a session from your phone or claude.ai.
- **File previews:** images, video, audio, PDF, Word, Excel, PowerPoint, Markdown, code.
- **Terminal shortcuts that work on Windows:** Ctrl+V and Shift+Insert paste, Ctrl+Shift+C copies, Ctrl+Backspace deletes a word.
- **Interface size:** 100% keeps the same proportions on any screen, or pick 90–150%. Small windows stay tidy.
- **Colour modes, themes and fonts** in Settings: Dark, Dark grey, Grey or Light, six accents or your own colour, and any font installed on your PC.
- **Updates:** Relay downloads new versions by itself; one click restarts into the update.
- **Other coding agents** next to Claude Code: their chats show in the same sidebar, and **+** asks which agent to start. See below.

## Other agents

Relay lists only the agents installed on your PC.

| Agent | Status |
|---|---|
| Claude Code | Full support |
| OpenAI Codex CLI | Supported and tested |
| Google Antigravity CLI (`agy`) | Supported: chats, the chat view and resuming tested |
| Gemini CLI, OpenCode, GitHub Copilot CLI, Cursor CLI, Amp, Kiro CLI | Built from each tool's documentation, **not yet tested** — please open an issue if something doesn't show or start correctly |

Claude-only features (model/effort/mode switches, Rewind, Remote Control) are hidden in other agents' chats.

## Install

Download the installer for your system from the Releases page:

| Your computer | File |
|---|---|
| Windows | `Relay-Windows-Setup-0.3.3.exe` |
| Mac with Apple chip (M1–M4) | `Relay-Mac-arm64-0.2.2.dmg` |
| Mac with Intel chip | `Relay-Mac-x64-0.2.2.dmg` |
| Linux | `Relay-Linux-0.2.2.AppImage` |

Relay updates itself after that.

The builds are not code-signed yet. On Windows, SmartScreen may warn on first launch ("More info" → "Run anyway"). On macOS, the first launch is blocked: open **System Settings → Privacy & Security** and click **Open Anyway**.

You need [Claude Code](https://docs.anthropic.com/en/docs/claude-code) (or one of the other agents above) installed and signed in.

## Development

**Windows (0.3, all Rust):** the app is in `native/`.

```bash
cd native
cargo run                             # start it
cargo test -- --test-threads=1
cargo build --release
makensis -DVERSION=0.3.3 installer/relay-native.nsi   # the installer (NSIS 3)
```

**Mac and Linux (0.2, web interface):** the app is in `rust/`, its interface in `public/`. The Build workflow in the Actions tab makes the installers.

## Licence

MIT. See [LICENSE](LICENSE).
