# HGDS design

HGDS (Huggingface Downloader Service) is a calm tool for one administrator. The look follows the
Hugging Face model pages: white and soft gray, thin borders, rounded cards, names in a mono font.
The brand is our own: a sun, because HGDS is part of the Helios module. We do not use the Hugging
Face logo, emoji or mascot.

## The sun

| Form | Where | Meaning |
|---|---|---|
| Logo | Header, login, settings, favicon | A sun whose lowest ray is a download arrow |
| `SunArc` | The running download | The sun moves from left to right. Gray and hollow means waiting |
| `RayDial` | Rows, cards, files | 12 rays (8 when small) light up with progress |
| `EmptyState` | Empty and error screens | Rising sun: nothing here yet. Red outline: an error |
| `HeroArc` | Discover | Decoration only |

Progress is always written as a number too. Color alone never carries a meaning.

## Tokens

All tokens are CSS variables in `web/src/app.css`. Dark values sit under `[data-theme='dark']`.
Tailwind's own palette is off, so only these colors exist.

| Token | Light | Dark | Use |
|---|---|---|---|
| `bg`, `sunk`, `surface`, `raised` | `#fff` `#f7f8fa` `#fff` `#f1f3f6` | `#0b0f17` `#0e131d` `#121824` `#1a2231` | Page, bands, cards, hover |
| `line`, `line-strong` | `#e3e7ed` `#c6cdd8` | `#222b3b` `#37435a` | Borders |
| `control` | `#868fa0` | `#69758c` | Border of inputs (3:1) |
| `ink`, `ink-2`, `ink-3` | `#10151f` `#434c5c` `#5f6979` | `#eef1f6` `#b7c0cf` `#8f9bb0` | Text: main, normal, quiet |
| `sun` + `on-sun` | `#ffbe1a` `#1f1500` | `#ffc22e` `#1f1500` | Main button, badges |
| `sun-strong` | `#d07300` | `#ffab1f` | Progress, focus ring, active tab |
| `sun-ink`, `sun-soft`, `sun-line` | `#8a4f00` `#fff6de` `#f1d48a` | `#ffcd5e` `#271f0f` `#574318` | Amber text, selected, warnings |
| `ok`, `danger`, `info` | `#14784a` `#b42318` `#1c5ccc` | `#54cb93` `#ff9184` `#86b4ff` | States, each with a `-soft` background |
| `tag-text/vision/audio/multi` | blue, violet, teal, pink | lighter forms | Icons of tasks and formats |

- Text: Source Sans 3, 16 px. Names, paths and commits: IBM Plex Mono. Numbers have equal width.
- Corners: controls 8 px, cards 12 px, chips round.
- One yellow button per view: the main next step.
- `web/e2e/contrast.spec.ts` measures the main pairs in both themes (text 4.5:1, graphics 3:1).

## Layout

| Width | What changes |
|---|---|
| below 768 px | Tab bar at the bottom, one column, filters behind a button |
| 768 px | Menu in the header without icons |
| 1024 px | Filter column, details column, icons in the menu |
| 1280 px | Two columns of model cards; page is 1280 px at most |

The storage status is in the header at every width. The smallest supported width is 360 px.

## Components

- Classes in `app.css`: `btn`, `card`, `chip`, `input`, `link`, `skeleton`, `modal`.
- `Dialog` is a native modal `<dialog>`. Tab stays inside, Escape closes, focus goes back.
  `confirm.ask()` opens the one shared question box.
- `Notice` (info, warning, error), `ErrorState` (explains an error code), `EmptyState`.
- `FileTree`, `Presets`, `SpaceMeter`: choosing files. `JobHero`, `JobRow`, `JobFiles`: downloads.
- `Palette`: Ctrl/Cmd+K. `/` focuses the search on Discover.

## Decisions

- **Hash addresses** (`#/downloads`). They work with any static server and need no fallback route.
- **All text** is in `src/lib/strings.ts`. Error codes turn into a short title and a next step there.
- **Live data** comes from `/api/events`. A 401 leads to login. If the stream fails, the app loads
  `/api/jobs` and `/api/storage` and tries again after 1 to 15 seconds. The "no connection" banner
  waits 1.5 seconds, so a short restart does not flash.
- **Only a visible tab has a stream.** A browser allows six connections per server for all its tabs. A tab
  closes its stream 5 seconds after it is hidden, and opens a new one when it is shown. A tab that opens in
  the background has none. This is not an outage, so no banner shows. A hidden tab has no percentage in its
  title, because the number would be old. A job that ended meanwhile is announced when the tab is back.
- **A silent server is offline.** The server sends `ping` every 15 seconds. After 40 seconds without any
  message the page shows the banner and connects again. It counts as connected at the first message.
- **Requests have a time limit**: 15 seconds; 60 for storage tests and saving settings; 90 for everything
  that asks Hugging Face (search, model, new download).
- **A download sends the commit that the page shows**, so the files are exactly those on the screen.
- **Presets** always keep config, tokenizer, code, license and README files. A GGUF preset takes all parts of one
  quantization plus one vision projector (F16 first). The high noise and low noise files of one video model
  are one set.
- **Start choice** (`src/lib/files.ts`): safetensors, if they are at least half as large as all GGUF files
  together, or, without GGUF files, as the largest other model. Else one complete GGUF set: Q4_K_M
  (also `UD-`), then other 4 bit, then 5, 6, 3, 8, 2 and 1 bit. Draft models, MTP, LoRA, VAE, text encoders
  and other helpers are never the start choice and are no preset beside a model; they stay in the file list.
  If no file is clearly the model, nothing is selected and the page says so. Without GGUF and large
  safetensors files: all files. `e2e/defaults.spec.ts` checks 44 real file lists.
- **Space**: free space minus the reserve minus what unfinished downloads still need. Too large is a
  warning, not a block, because files that already exist are skipped. The server decides.
- **Clicking Cancel asks first.** The question says that unfinished files are deleted and that finished
  files stay, with their folder. Remove always says that model files stay.
- **One job per model folder.** If a running or failed job blocks a new one, the message says which case
  it is and links to that job (`#/downloads?job=ID`). The page then marks the job and moves the focus to it.
- **The focus stays with the job.** Pause, Resume and Retry move a job to another section. The focus goes to
  the button that took the place (`jobfocus.ts`), or to the page title when the job left the page.
- **A choice wins over an older answer.** Settings that were requested before a save do not replace it.
- **A job that waits says why** in its state text, not its place in line.
- **The library counts folders**, not downloads. A file that two downloads share counts once.
- **The event stream wins.** An answer to a click is ignored if an event about the same job came in
  between, because the event is newer.
- **Old model names**: the Hub redirects them. The page shows the new name, which the folder also uses.
- **Toasts stay above the download bar**, so they never cover its button.
- **Theme**: follows the system; the choice is stored as `hgds.theme`. `public/theme.js` sets it before
  the first paint.
- **CSP** `default-src 'self'`: no inline script or style, no `data:` fonts, no `{@html}`, no outside
  requests. `web/e2e/dist.spec.ts` tests the real build under this rule.
- **Motion** is small and stops with `prefers-reduced-motion`.

## Mock and tests

- `VITE_MOCK=1 pnpm dev`, then for example `/?scenario=first-run#/`. Add `&freeze=1` to stop time.
  The scenario names are in `src/mock/index.ts`. The password is `sunrise`.
- `pnpm test` starts its own servers (ports 5187 and 5188; change with `HGDS_E2E_PORT`). Stop other dev
  servers of this folder first, because Vite allows only one. `CHROMIUM_PATH` picks another browser.
- `pnpm test:real` tests the real server binary with a fake Hugging Face (`e2e-real/hub.mjs`). Each test has
  its own server, ports (from 18700, change with `HGDS_REAL_PORT`) and temporary folders. Build first:
  `pnpm build`, then `scripts/cargo-capped.sh build --release -p hgds-server`. `HGDS_SERVER_BIN` picks
  another binary; a debug build reads `web/dist` from the disk.
- Playwright keeps every page visible. `e2e/visibility.ts` replaces `document.visibilityState` and sends the
  event of the browser. `e2e-real/tabs.spec.ts` uses it with eight tabs and real connections.
- `node e2e-real/shots.mjs OUT_DIR` takes screenshots of states that only a real server makes.
  `node e2e-real/live.mjs OUT_DIR` checks the live Hugging Face. It is a manual check, not a test.
- `node e2e/shots.mjs OUT_DIR URL` takes screenshots of every screen at 360, 768 and 1440 px.
