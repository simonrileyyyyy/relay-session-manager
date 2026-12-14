# Relay Session Manager

A clean desktop app for running many Claude Code sessions at once, and reading them as chats instead of raw terminals.

> Relay is an independent project. It is not made by or affiliated with Anthropic.

![Relay showing a Claude Code session as a chat](docs/media/chat.png)

## See it work

Start a session from the **+** menu, type what you want, and answer Claude's questions with a click. Nothing to type in a terminal.

![Starting a session, sending a message and approving a command](docs/media/chat.gif)

Switch model, effort and mode from the message box, flip between the chat and the raw terminal, and manage sessions with a right-click.

![Model, effort and mode menus, the chat and terminal switch, and a session's right-click menu](docs/media/menus.gif)

**Projects** keep one piece of work together: notes Claude reads at the start of every chat, a checklist, and the chats working on it.

![Adding notes and a checklist to a project](docs/media/project.gif)

| Terminal view | Settings |
| --- | --- |
| ![The same session in the terminal view](docs/media/terminal.png) | ![Settings with model, effort, permissions, interface size and colour theme](docs/media/settings.png) |

## What it does

- **Every session in one window.** Sessions from every folder, grouped by folder, with live status: working, waiting for you, idle.
- **Chat view.** Each session reads like a conversation: your messages, Claude's replies, folded tool steps, inline pictures and videos. Switch to the terminal view at any time.
- **Answer Claude in place.** Permission prompts and questions show as cards with buttons.
- **A real message box.** Select, copy, paste, undo, attach photos and files.
- **Model, effort and mode** per session, switched from the message box without typing commands.
- **Usage limits** with reset times for the 5-hour, weekly and Fable limits.
- **Projects:** one piece of work in one place: notes Claude reads, a checklist, and the chats working on it.
- **Folders:** pin, archive, drag sessions between folders, delete a folder's sessions (to the Recycle Bin / Trash, after two confirmations).
- **Remote Control** toggle for continuing a session from your phone or claude.ai.
- **File previews:** images, video, audio, PDF, Word, Excel, PowerPoint, Markdown, code.
- **Interface size:** 100% keeps the same proportions on any screen, or pick 90–150%. Small windows stay tidy.
- **Colour themes and fonts** in Settings, including any font installed on your PC.
- **Updates:** Relay downloads new versions by itself; one click restarts into the update.
- **Other coding agents** next to Claude Code: their chats show in the same sidebar, and **+** asks which agent to start. See below.

## Other agents

Relay lists only the agents installed on your PC.

| Agent | Status |
|---|---|
| Claude Code | Full support |
| OpenAI Codex CLI | Supported and tested |
| Gemini CLI, OpenCode, GitHub Copilot CLI, Cursor CLI, Amp, Kiro CLI | Built from each tool's documentation, **not yet tested** — please open an issue if something doesn't show or start correctly |

Claude-only features (model/effort/mode switches, Rewind, Remote Control) are hidden in other agents' chats.

## Install

Download the installer for your system from the Releases page:

| Your computer | File |
|---|---|
| Windows | `Relay-Windows-Setup-<version>.exe` |
| Mac with Apple chip (M1–M4) | `Relay-Mac-arm64-<version>.dmg` |
| Mac with Intel chip | `Relay-Mac-x64-<version>.dmg` |
| Linux | `Relay-Linux-<version>.AppImage` |

Relay updates itself after that.

The builds are not code-signed yet. On Windows, SmartScreen may warn on first launch ("More info" → "Run anyway"). On macOS, the first launch is blocked: open **System Settings → Privacy & Security** and click **Open Anyway**.

You need [Claude Code](https://docs.anthropic.com/en/docs/claude-code) (or one of the other agents above) installed and signed in.

## Development

```bash
npm ci
npm start                # bundles the front-end libraries and starts the app
npm run electron-dev     # same, with a separate dev data folder
npm test
```

Installers: `npm run build:win`, `npm run build:mac`, `npm run build:linux`. Pushing a `v*` tag builds all of them in GitHub Actions and attaches them to a draft release.

## Licence

MIT. See [LICENSE](LICENSE).
