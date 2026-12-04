# HGDS design

HGDS (Huggingface Downloader Service) is a calm tool for one administrator. The look follows the
Hugging Face model pages: white and soft gray, thin borders, rounded cards, names in a mono font.
The brand is our own: a sun, because HGDS is part of the Helios module. We do not use the Hugging
Face logo, emoji or mascot.

## The sun

| Form | Where | Meaning |
|---|---|---|
| Logo | Header, login, settings, favicon | A sun whose lowest ray is a download arrow |
| `SunArc` | The running download | The sun moves from left to right with the progress. At night (`lib/sun.ts`) it is a moon, the path has the color of the moon and the ticks are stars. Gray and hollow means waiting |
| `RayDial` | Rows, cards, files | 12 rays (8 when small) light up with progress |
| `EmptyState` | Empty and error screens | Rising sun: nothing here yet. Red outline: an error |
| `HeroArc` | Discover | Decoration only. The sun stands where it is at the local time (`lib/sun.ts`, place from the time zone) and has its color: red, orange, amber, yellow. At night a moon takes the path and the ticks are stars. Below 912 px the whole path is above the heading |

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
| `ok`, `danger`, `info` | `#14784a` `#b42318` `#1c5ccc` | `#54cb93` `#ff9184` `#86b4ff` | States, each with a `-soft` background and a `-line` border |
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
- `Notice` (info, success, warning, error), `ErrorState` (explains an error code), `EmptyState`.
- `KindTag` marks a dataset. A model has no mark. `lib/datasets.ts` knows the files and tags of datasets.
- `FileTree`, `Presets`, `SpaceMeter`: choosing files. `JobHero`, `JobRow`, `JobFiles`: downloads.
- `TokenSettings`, `AccessProfileForm`: sections of Settings. `AccessPanel`, `AccessDialog`: access to a gated model or dataset.
- `DataGrid`, `CellValue`, `CellInspector`, `FilePicker`, `SchemaTable`, `ColumnType`: the data preview
  (`pages/DataPreview.svelte`, `lib/preview.ts`). It shows the Parquet files of a finished download.
- `PlainText`: text of strangers (`lib/untrusted.ts`), as text nodes and https links only.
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
- **The data preview** is at `#/library/<job>/data`. The server reads one page of rows (`GET /api/jobs/{id}/preview`),
  never the whole file. The address keeps the file, the row and the view, and replaces itself, so Back goes to the
  Library. The page keeps the last 24 pages and cancels an old request when the user moves on.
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
- **Models and datasets** share the pages. The switch on Discover is in the address (`#/?kind=dataset`), and a dataset
  page is `#/dataset/owner/name`. Everything is found by kind and id, because the two can have the same id. What a
  screen reader says ends with "(dataset)". A job without a kind is a model.
- **Dataset presets**: all files (the start choice), one file format, or one part (train, validation, test) from the
  file names. README and license files are always added. No rule about weights or quantizations applies.
- **Links**: `lib/modelref.ts` reads them. A pasted link opens its page at once, in the search and in Ctrl/Cmd+K. A
  typed or dropped one opens with Enter or the button. A paste into other text opens nothing, unless it completes one
  link. `owner/name` alone means the kind that Discover shows; the palette offers both.
- **Thousands of files**: folders start closed above 200 files, and a folder with one thing in it is one row with it.
  Rows come in pages of 300. The choice is one new set for each click. A running download sorts its list once, draws
  6 or 10 files, and adds 100 for each click. `e2e/datasets.spec.ts` has time limits with 5043 files.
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
- **A typed token is forgotten** when it is saved, when the user cancels, when its field is hidden and when the page
  closes. It is never in the browser storage. If the answer to a save is lost, the settings are loaded again to see if
  it was saved.
- **Only a click on the button sends an access form.** The dialog has no `<form>`, so Enter in a field does nothing. The
  text beside the button says what it does, because the authors choose its label.
- **An answer that its control cannot show counts as missing**, so nothing is sent unseen.
- **A lost answer to an access request**: nothing can be sent until the state is known, so the user does not send twice.
  The dialog and, after it is closed, the panel have a button that asks for the state. Closing asks too.
- **The browser can close a dialog without asking** (several Escapes). `Dialog` opens it again if its owner keeps it, as
  while an access request is on its way.
- **New terms**: the form on the screen never changes by itself, and its `form_id` is what is sent. If the authors
  changed it, the dialog loads the new form, says that nothing was sent, keeps what was written, and waits. All boxes
  are off again, also those that the profile ticks: they were a yes to the old text. Below the new text is one more,
  "I have read the new terms". Without it nothing is sent, so a second click cannot accept a text that nobody read.
- **The words of model authors** (terms, title, button) lose all tags. A link shows its real host when its text does not.
- **Links to a section of Settings**: `#/settings?section=token` or `access`. The focus moves to its title.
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
