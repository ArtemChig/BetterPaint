# BetterPaint

**A better Paint for solving math problems, with your Claude built in.**

Write math with your mouse on an infinite dark canvas, paste in problem screenshots, sketch diagrams — then select your handwriting and press **=**. Claude reads it and writes the answer right next to it. Or press **/** and ask anything about the selection: Claude answers in a side card, and draws on the canvas only when you ask it to.

![BetterPaint: handwritten 7×8 answered with 56, a physics problem answered with a = 3.04 m/s², and a force diagram](docs/screenshot.jpg)

## Download

**[⬇ Download BetterPaint.exe](https://github.com/ArtemChig/BetterPaint/releases/latest/download/BetterPaint.exe)** — Windows 10/11 (64-bit), about 1.7 MB.

1. Run `BetterPaint.exe` and choose **Yes** to install it (no admin rights needed).
2. From then on: press **Win**, type **bett**, hit **Enter**.

Windows SmartScreen may warn about an unrecognized app because BetterPaint isn't code-signed. Click **More info → Run anyway**.

**Updates:** BetterPaint checks this repository for new releases. When one is out, a small **Update** button appears in the top-right corner. Click it and BetterPaint downloads the new version and restarts, with your canvas intact.

## Why it's better than Paint for math

- **Infinite canvas** — no edges; draw anywhere, scroll and zoom freely.
- **Paste anything** — `Ctrl+V` pastes screenshots (`Win+Shift+S`), images copied from browsers and apps, or image files copied in Explorer. Drag-and-drop works too.
- **Transparent canvas, dark theme** — empty space is transparent (saved PNGs keep it), shown on a dark background that's easy on the eyes.
- **Claude evaluates your handwriting** — select an expression or a whole word problem and press `=`.
- **Ask Claude about anything you selected** — press `/`, type a question ("is step 2 right?", "label the forces", "solve it and write the answer here"). The text answer appears in a card next to the selection; Claude draws on the canvas only when your question asks for it, as one undoable step.
- **Copy what you see** — `Ctrl+C` pastes into chats and documents with the dark canvas background, so white handwriting stays visible (`Ctrl+Shift+C` copies with transparency).
- **Never lose your work** — the canvas is kept when you close BetterPaint and comes back next time (you can switch this off to get Paint-style "save?" prompts).
- **Fast** — native Rust + Win32, opens in about 40 ms.
- **The basics, done well** — brush, eraser (or right-drag with any tool), box select / move / duplicate, line, arrow, rectangle, ellipse, colors, undo/redo, a Photoshop-style brush cursor, and an optional grid.

## Use your Claude

Open **Settings** (gear icon, or `Ctrl+,`) and sign in one of two ways:

| | How | Billing |
|---|---|---|
| **Claude subscription** (Pro/Max) | Install [Claude Code](https://code.claude.com/docs/en/setup), then click **Sign in with Claude** in Settings. BetterPaint runs Claude Code in the background; it never sees your login. | Counts toward your plan's usage |
| **Anthropic API key** | Copy a key from [console.anthropic.com](https://console.anthropic.com), click **Paste API key**. It's checked, then stored encrypted for your Windows account (DPAPI). | Pay-as-you-go API billing |

If both are set up, the API key is used. Answers come from Claude Opus 5.5. Only the area you select is sent (with your question, for `/`), and only when you press `=` or ask.

## Shortcuts

| Key | Action |
|---|---|
| `B` / `E` | Brush / eraser (right-drag erases with any drawing tool) |
| `S` | Select — drag inside a selection to move it, `Ctrl`+drag to duplicate |
| `L` `A` `R` `O` | Line, arrow, rectangle, ellipse (hold `Shift` to snap) |
| `=` | Evaluate the selected handwriting with Claude |
| `/` | Ask Claude a question about the selection (`Enter` asks, `Shift+Enter` new line, `Esc` cancels) |
| `1`…`0` | Palette colors · `Alt`+click picks a color from the canvas |
| `[` `]` | Brush size (or `Alt`+wheel) |
| Wheel / `Shift`+wheel | Scroll / scroll sideways |
| `Ctrl`+wheel | Zoom at the cursor · `Ctrl+0` = 100% · `F` = fit everything |
| Middle-drag | Pan (or hold `Space` and drag) |
| `Ctrl+V` / `Ctrl+C` / `Ctrl+X` | Paste image / copy / cut selection (copies look like the canvas) |
| `Ctrl+Shift+C` | Copy the selection with a transparent background |
| `Ctrl+A`, `Delete` | Select everything, delete selection |
| `Ctrl+Z` / `Ctrl+Y` | Undo / redo |
| `Ctrl+S` / `Ctrl+Shift+S` | Save as PNG (with transparency) / save as |
| `Ctrl+O` / `Ctrl+N` | Open or insert an image / new canvas |
| `Ctrl+,` | Settings |
| `F1` | All shortcuts |

## Build from source

Needs [Rust](https://rustup.rs) (stable) on Windows.

```powershell
cargo test --bin BetterPaint   # engine, rendering, AI-parsing and session tests
.\build.ps1                    # release build -> dist\BetterPaint.exe (icon + manifest embedded)
.\install.ps1                  # install your build for the current user
```

Releasing a new version: bump `version` in `Cargo.toml`, commit, then run `.\release.ps1 "what changed"`. It tags the commit, pushes, and publishes `BetterPaint.exe` as a GitHub release; installed copies then offer the update.

Code map: `src/canvas.rs` (sparse tile canvas, strokes, undo) · `src/render.rs` (multithreaded compositing, mipmaps) · `src/app.rs` (input, tools, frames) · `src/ui.rs` (toolbar, Settings, overlays) · `src/ai.rs` (Claude: API key and Claude Code) · `src/update.rs`, `src/install.rs`, `src/session.rs`, `src/net.rs` (updates, self-install, kept canvas, HTTPS).

## Uninstall

Windows **Settings → Apps → Installed apps → BetterPaint → Uninstall**. This removes the app, its Start menu entry, settings, kept canvas and saved API key.

## License

[MIT](LICENSE)
