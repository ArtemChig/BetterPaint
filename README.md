# BetterPaint

**A better Paint for solving math problems, with your Claude or ChatGPT built in.**

Write math with your mouse on an infinite dark canvas, paste in problem screenshots, sketch diagrams — then select your handwriting and press **=**. The AI reads it and writes the answer right next to it. Or press **/** and ask anything about the selection: the answer appears in a side card, and the AI draws on the canvas only when you ask it to.

![BetterPaint: handwritten 7×8 answered with 56, a physics problem answered with a = 3.04 m/s², and a force diagram](docs/screenshot.jpg)

## Download

### Windows 10/11

**[⬇ Download BetterPaint-Setup.exe](https://github.com/ArtemChig/BetterPaint/releases/latest/download/BetterPaint-Setup.exe)** (64-bit, about 2 MB)

1. Run it and click **Install** (no admin rights needed; tick the box for a desktop shortcut).
2. From then on: press **Win**, type **bett**, hit **Enter**.

Windows SmartScreen may warn about an unrecognized app because BetterPaint isn't code-signed: click **More info → Run anyway**.

### macOS 11 or later (Apple Silicon and Intel)

**[⬇ Download BetterPaint-macOS.dmg](https://github.com/ArtemChig/BetterPaint/releases/latest/download/BetterPaint-macOS.dmg)**

1. Open the .dmg and drag **BetterPaint** into **Applications**.
2. BetterPaint isn't notarized by Apple, so the first launch needs one extra step:
   - macOS 15 and later: open it once, then go to **System Settings → Privacy & Security** and click **Open Anyway**.
   - macOS 14 and earlier: right-click BetterPaint in Applications → **Open** → **Open**.

On the Mac, shortcuts use **⌘** where Windows uses Ctrl (⌘Z, ⌘S, ⌘-scroll to zoom), Control-click is a right click, and trackpads scroll with two fingers and zoom with a pinch.

### Updates

You only download once. BetterPaint checks this repository for new releases; when one is out, a small **Update** button appears in the top-right corner. Click it and BetterPaint downloads the new version and restarts on the board you were working on.

## Boards and the Library

Every board is a `.bpaint` file — like Photoshop's `.psd`, it can live in any folder, and BetterPaint remembers where.

- **A fresh board every time you open BetterPaint.** The first `Ctrl+S` asks where to save it, like Photoshop; after that, changes are saved to that file automatically. Leaving a board you never saved asks whether to save it. Prefer to save by hand? Turn autosave off in Settings.
- **The Library** (grid button on the toolbar, or `Ctrl+L`) shows all your boards with previews and when you last opened them. Click one to open it; hover to **Rename** it, show it in its **Folder**, or **Delete** it (to the Recycle Bin / Trash).
- `Ctrl+S` saves, `Ctrl+Shift+S` saves the board somewhere else, `Ctrl+O` opens a board (or pulls an image onto the current one), `Ctrl+E` exports a PNG. On Windows, double-clicking a `.bpaint` file opens it.

## Menus

Like Photoshop, everything is also in the menu bar at the top:

- **File** — New Board, Open, Open Recent, Library, Save, Save As, Export as PNG, Show in Folder, Settings, Exit
- **Edit** — Undo, Redo, Cut, Copy, Copy with Transparency, Paste, Delete, Select All, Deselect, Free Transform, Transform (flip, rotate 90°/180°)
- **View** — Zoom In/Out, Actual Size, Fit Everything, Back to the Start, Grid
- **AI** — Evaluate Selection, Ask About Selection, answer with Claude or ChatGPT, sign-in and API keys
- **Help** — Keyboard Shortcuts, Check for Updates, What's New, GitHub, About

Open them with the mouse or with `Alt+F` / `E` / `V` / `A` / `H` (`⌥` on a Mac), then use the arrow keys and `Enter`.

## Why it's better than Paint for math

- **Infinite canvas** — no edges; draw anywhere, scroll and zoom freely.
- **Paste anything** — `Ctrl+V` pastes screenshots, images copied from browsers and apps, or image files. Drag-and-drop works too.
- **Transparent canvas, dark theme** — empty space is transparent (exported PNGs keep it), shown on a dark background that's easy on the eyes.
- **The AI evaluates your handwriting** — select an expression or a whole word problem and press `=`.
- **Ask about anything you selected** — press `/`, type a question ("is step 2 right?", "label the forces", "solve it and write the answer here"). The text answer appears in a card next to the selection; the AI draws on the canvas only when your question asks for it, as one undoable step.
- **Copy what you see** — `Ctrl+C` pastes into chats and documents with the dark canvas background, so white handwriting stays visible (`Ctrl+Shift+C` copies with transparency).
- **Fast** — native Rust, opens in milliseconds.
- **Free Transform, like Photoshop** — select something (or paste an image) and press `Ctrl+T`: drag the corner handles to resize (proportionally; hold `Shift` for free, `Alt` from the center), the edge handles to stretch, inside to move, outside to rotate (`Shift` snaps to 15°). Right-click to flip or turn it by 90°/180°. `Enter` applies, `Esc` cancels. Flips and quarter turns are pixel-exact.
- **The basics, done well** — brush, eraser (or right-drag with any tool), box select / move / duplicate, line, arrow, rectangle, ellipse, colors, undo/redo, a Photoshop-style brush cursor, and an optional grid.

## Use your Claude or ChatGPT

Open **Settings** (gear icon, or `Ctrl+,`), choose **Claude** or **ChatGPT** under *Answer with*, and sign in one of two ways:

| | How | Billing |
|---|---|---|
| **Claude subscription** (Pro/Max) | Install [Claude Code](https://code.claude.com/docs/en/setup), then click **Sign in with Claude**. | Your plan's usage |
| **ChatGPT subscription** (Plus/Pro…) | Install the [Codex CLI](https://github.com/openai/codex#quickstart) (`npm install -g @openai/codex`, or `brew install --cask codex` on a Mac), then click **Sign in with ChatGPT**. | Your plan's usage |
| **Anthropic API key** | Copy a key from [console.anthropic.com](https://console.anthropic.com), click **Paste API key**. | Pay-as-you-go |
| **OpenAI API key** | Copy a key from [platform.openai.com](https://platform.openai.com/api-keys), click **Paste API key**. | Pay-as-you-go |

With a subscription, BetterPaint runs the official CLI in the background and never sees your login. API keys are checked, then stored encrypted (Windows DPAPI / the macOS Keychain). If both are set up for the chosen AI, the API key is used. Only the area you select is sent (with your question, for `/`), and only when you press `=` or ask. API answers come from Claude Opus 5.5 or GPT-6.2 Astra; subscriptions use the CLI's default model.

## Shortcuts

On a Mac, read `Ctrl` as `⌘` and `Alt` as `⌥`.

| Key | Action |
|---|---|
| `B` / `E` | Brush / eraser (right-drag erases with any drawing tool) |
| `S` | Select — drag inside a selection to move it, `Ctrl`+drag to duplicate |
| `L` `A` `R` `O` | Line, arrow, rectangle, ellipse (hold `Shift` to snap) |
| `=` | Evaluate the selected handwriting |
| `/` | Ask a question about the selection (`Enter` asks, `Shift+Enter` new line, `Esc` cancels) |
| `1`…`0` | Palette colors · `Alt`+click picks a color from the canvas |
| `[` `]` | Brush size (or `Alt`+wheel) |
| Wheel / `Shift`+wheel | Scroll / scroll sideways |
| `Ctrl`+wheel | Zoom at the cursor · `Ctrl+0` = 100% · `F` = fit everything |
| Middle-drag | Pan (or hold `Space` and drag) |
| `Ctrl+V` / `Ctrl+C` / `Ctrl+X` | Paste image / copy / cut selection (copies look like the canvas) |
| `Ctrl+Shift+C` | Copy the selection with a transparent background |
| `Ctrl+A` / `Ctrl+D`, `Delete` | Select everything / deselect, delete selection |
| `Ctrl+T` | Free Transform the selection: resize, rotate, right-click to flip (`Enter` applies, `Esc` cancels) |
| `Ctrl+Z` / `Ctrl+Y` | Undo / redo |
| `Ctrl+L` | Library of all your boards |
| `Ctrl+N` / `Ctrl+O` | New board / open a board or image |
| `Ctrl+S` / `Ctrl+Shift+S` | Save the board (asks where the first time) / save it somewhere else |
| `Ctrl+E` | Export as PNG |
| `Ctrl+,` | Settings |
| `Alt+F` `E` `V` `A` `H` | Open a menu (arrows and `Enter` to choose) |
| `F1` | All shortcuts |

## Build from source

Needs [Rust](https://rustup.rs) (stable).

On Windows:

```powershell
cargo test --bin BetterPaint   # engine, rendering, boards, AI-parsing tests
.\build.ps1                    # release build -> dist\BetterPaint.exe and dist\BetterPaint-Setup.exe
.\install.ps1                  # install your build for the current user
```

On a Mac, `cargo run --release` runs it; `.github/workflows/macos-app.yml` shows how the `.app` and `.dmg` are put together.

Releasing a new version: bump `version` in `Cargo.toml`, commit, then run `.\release.ps1 "what changed"` on Windows. It tags the commit, pushes, and publishes the Windows files as a GitHub release; GitHub Actions then builds the macOS app and attaches `BetterPaint-macOS.dmg` and `.zip`. Installed copies on both systems then offer the update.

Code map: `src/canvas.rs` (sparse tile canvas, strokes, undo) · `src/render.rs` (multithreaded compositing, mipmaps) · `src/app.rs` (input, tools, frames) · `src/ui.rs` (toolbar, Library, Settings, overlays) · `src/board.rs`, `src/library.rs` (.bpaint files and the Library) · `src/ai.rs` (Claude and ChatGPT: API keys and CLIs) · `src/update.rs`, `src/install.rs`, `src/net.rs` (updates, installer, HTTPS) · `src/mac/` (the macOS window, text and input layer).

## Uninstall

- **Windows:** Settings → Apps → Installed apps → BetterPaint → Uninstall. This removes the app, its Start menu entry, settings and saved API keys. Your boards are kept.
- **macOS:** drag BetterPaint from Applications to the Trash. Settings live in `~/Library/Application Support/BetterPaint`; saved API keys are in the Keychain under "BetterPaint". Your boards are kept.

## License

[MIT](LICENSE)
