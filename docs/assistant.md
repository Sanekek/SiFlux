# Assistant and MCP bridge

The assistant is optional. **Edit → Preferences… → Assistant → AI features** turns
it off completely, and every feature works without it.

Choose a backend from the menu on the panel title. Every backend gets the same
prompt, hidden secrets and limits, and must return one reply matching
[`reply.json`](../rust-ui/src/assistant/reply.json). Nothing applies until it
passes the shared validation. Then it is [in the editor](#edits), and you can undo it.

Contents: [Modes](#modes) · [Builds and simulations](#builds-and-simulations) · [Uploads](#uploads) · [Hidden passwords and keys](#hidden-passwords-and-keys) · [Placing parts](#placing-parts) · [Calculated circuits](#calculated-circuits) · [Edits](#edits) · [Backends](#backends) · [Chat history](#chat-history) · [MCP bridge](#mcp-bridge) · [Verified so far](#verified-so-far)

## Modes

- **Agent** shares the board, all project files including unsaved text and
  `AGENTS.md`, wiring and completed chat turns. Assistants can edit existing
  files (including `AGENTS.md`) with targeted search-and-replace edits or full
  replacements, and can create new supported project files (such as `.h`,
  `.cpp`, `.md`, `.json` or under `src/`). Library names and versions are
  shared, never library sources. [Passwords and
  keys](#hidden-passwords-and-keys) are hidden first.
- **Chat only** shares no project data and allows no changes or runs. Switching
  modes keeps the conversation and applies from the next message. Chat only
  leaves out earlier Agent messages, because they can quote the project.
- **Auto** lets the assistant [build and simulate](#builds-and-simulations) by
  itself in projects that you trust. It is on from the start.
- Suggested terminal commands are only shown and copied, never run. Risky ones
  carry a warning.
- Replies stream live into the chat as they arrive and show common Markdown.
  When a backend emits reasoning or thinking tokens, they appear in a
  collapsible **Thinking** section above the reply while it runs and are cleaned
  up once the reply finishes unless **Edit → Preferences… → Assistant → Keep
  thinking after replies** is on. Links appear with their address and are never
  opened. The copy button in a reply header copies the original text.
- **Image attachments**: paste (`Ctrl+V`), drag-and-drop, or click the image
  button in the composer to attach up to 8 images per message (PNG, JPEG or
  BMP), such as pinout diagrams, datasheet screenshots or breadboard photos.
  SiFlux decodes, downscales (up to 1568 px on the long edge) and re-encodes
  images off the UI thread—preferring PNG for crisp diagrams and JPEG (85%) for
  large photos over 500 KB—stripping EXIF/GPS metadata. Click any thumbnail in
  the composer or chat history to inspect it at full resolution. Images are
  supported on vision-capable models on Anthropic, OpenAI, Gemini, OpenRouter,
  Ollama and LM Studio (CLI backends do not support images yet). Earlier images
  stay available in follow-up turns within the request limit, and switching to a
  text-only model omits earlier images gracefully with a placeholder. Images are
  never scanned for passwords or keys, and photos never prove measured
  electrical behavior.
- Typing `/` in the composer opens local commands: `/usage` (dismissible card
  showing live account limits and usage while open for Codex, Claude Code,
  Antigravity, OpenCode and OpenRouter, refreshed silently every 30 s, or
  session info on other backends), `/new`, `/agent`, `/chat`, `/auto`,
  `/undo`, `/diff` and `/rules`.

Assistants cannot delete files, add libraries or use a shell. They can
[upload](#uploads) only after you allow it. One request runs at a time, with a 1 MiB prompt and a 256 KiB
reply. Old exchanges are left out when the history no longer fits.

## Builds and simulations

The assistant sees whether its change works, and goes on until it does:

1. It changes the project and asks for a build or a simulation.
2. In projects created in SiFlux or already [trusted](desktop.md#building), it
   starts right away. In untrusted projects opened from elsewhere (or changed
   outside SiFlux), SiFlux asks once first.
3. A simulation runs for 10 seconds. The assistant gets the result in another
   request and answers with a fix or with what it saw.

It goes on until the result is right. When it gets the same result 3 times within
its last 8 tries, it stops, and you choose whether it goes on. Each result is one
more request on your plan or API key. **Edit → Preferences… → Assistant →
Stop after** can set a limit from 1 to 20 on the tries of each message.

The box in the chat and the toolbar show each run. **Stop** ends it, and nothing
more is sent. A change of yours during a run ends the tries too. With **Auto** off,
you start each build with a button, and the result goes along with your next message.
Typing a follow-up while the assistant is busy steers it at the next step—stopping
extra calculation rounds, skipping the next automatic build or upload, or folding the
just-finished build or simulation result into your follow-up instead of another
automatic retry. **Steer now** interrupts an in-flight request, build, simulation or
serial read immediately (never an active upload to a board). **Stop** pauses pending
follow-ups until you send, edit or remove them.

The result has:

- up to 20 compiler messages, the log of a failed build, and the memory in use
- serial output, shortened in the middle beyond 8,000 bytes
- for each wired pin how often it changed, how long it was high, its rate and
  its state at the end, and the lowest and highest voltage of analog pins
- text of an LCD display, pulses of servos and what the simulator leaves out
- voltages and currents of the circuit as the pins were at the end

Passwords and keys are hidden, your home folder is `~` and the tool folder
`<tools>`, also in what the sketch prints. Nobody presses buttons during such a
run, so parts stay as they start. If you press or move something meanwhile, the
result says so and leaves out the voltages and currents at the end. **Restart**
is off during these runs. Pictures of OLED displays and LED matrices are not in the
result. A sketch without wiring gets a check of its LED pin only, which always takes
4 simulated seconds.
A simulation proves nothing about a real board.

## Uploads

Ask the assistant in the chat or an [external app](#mcp-bridge) to put the program on your
board. SiFlux then

1. runs the project in the simulator, if there is one for the board,
2. checks the circuit for exceeded limits and builds the program,
3. asks you, uploads it and reads for 10 seconds what the board prints.

If something is wrong before the upload, the assistant gets that instead and can fix it.
After the upload it gets the serial output, with
[passwords and keys hidden](#hidden-passwords-and-keys). It sees nothing else of the board and
can't send anything to it.

| Button | What it allows |
| --- | --- |
| **Allow** | This upload and the next ones, without asking |
| **Once** | This upload |

The chat and each external app need their own permission. You can also let all external
apps upload [without asking](#what-apps-may-do). A button with the name of the board
beside **Auto** shows that the chat may upload. Click it to end that. It also ends when

- you unplug the board, even if you connect the same one again
- an upload to the board fails, also one of yours
- you choose another board or port or the simulator, or open another project
- you close SiFlux.

After the upload of a board with built-in USB, the other assistants have to ask again.

You choose the port yourself, in the toolbar or when you press **Allow**. SiFlux notices at
the next upload that an idle board was unplugged, and then asks again. It asks for every
upload if

- **Auto** is off
- the circuit has too many states to check them all
- **Preferences → Boards → Ask before upload and serial** is on. SiFlux then doesn't read
  what the board prints either.

**Stop** also works during an upload. If the program was on the board already, the chat says so.

**SiFlux only knows the wiring in the drawing.** If yours is different, an upload can damage
parts. The limits are in [physical boards](hardware.md#rules-the-code-enforces). Uploads
work on Linux, Windows and macOS.

## Hidden passwords and keys

Before anything goes to an assistant or an external app, SiFlux puts a number
between stars, such as `***1***`, in place of:

- keys of well-known services, for example Anthropic, OpenAI, OpenRouter, Google
  and GitHub, and what follows `Bearer`
- private key blocks
- every API key that SiFlux has loaded
- text of 8 or more characters in quotes after a name such as `password`,
  `wifi_pass`, `token` or `apiKey`, and the password in `WiFi.begin("name", "…")`.
  For tokens and keys it also has to look like one.

Nothing is blocked. A line below your message says what was hidden and where,
whenever that changes. Folders, `token = 5` and examples such as `your_password`
stay as they are. A password that is found once is hidden everywhere, also in a
question about it, unless it is a plain word. In the output of a sketch plain
words are hidden too.

SiFlux puts the real values back into the edits and files of a reply before you
see the change. If a reply has other stars in place of a password, or uses one
outside of a file, nothing is applied. Replies in the chat keep stars. The
numbers change when SiFlux restarts, so external apps then have to read the
project again.

**Edit → Preferences… → Assistant → Hide passwords and keys** turns this off.
Then everything is sent as it is, also the API keys that SiFlux has loaded.

SiFlux cannot recognize every secret. A password in a sentence, such as "my wifi
is hunter2", is sent, and so is one in an unusual variable. The rules are in
[`hide.rs`](../rust-ui/src/assistant/hide.rs).

## Placing parts

An assistant picks the place of every part, and SiFlux draws the wires. The guidance in
`context` in [`assistant/prompt.rs`](../rust-ui/src/assistant/prompt.rs) tells every backend and MCP client
how large parts are, where their pins are and what makes a circuit easy to read. After a change, compare
circuits of the old and the new text with `placement_circuits`. It sends real requests, so ask first:

```sh
SIFLUX_ROUTES=/tmp/circuits cargo test -p siflux placement_circuits -- --ignored --nocapture
```

It prints wiring mistakes and saves the circuits for
[`routing_report`](design.md#wires), which scores and draws them. Replies differ from one time to the
next, so use `SIFLUX_RUNS=2` or more. Tune with the usual requests, and judge with `SIFLUX_ONLY=new`.

### What SiFlux corrects itself

Every change goes through these before it applies, also those of external apps. They cost no request.

- **Places**: new parts that are on others, or too close to the pins of the board, move to the next free place.
  Parts that are wired in a row move together. A new part turns if that makes its wires much shorter, but
  displays stay upright. Parts that were there before, and all wires, stay as they are. So does a proposal
  with more than 300 new parts ([`tidy.rs`](../rust-ui/src/canvas/tidy.rs)).
- **Names of pins**: `D2` and `Uno.D2` mean `uno.D2`, and `Relay.IN` is the relay if there is only one. A name
  that fits several parts is refused.

### One request for a real mistake

SiFlux checks the wiring of the last reply. It asks for a correction if the wiring would be refused, if a new part
has no wire or one with two pins has an open end, or if the [circuit check](simulation.md#circuit-check) finds a
new error, such as a short circuit or an LED without a resistor
([`correct.rs`](../rust-ui/src/assistant/correct.rs)). How a circuit looks is no reason.

- It asks once per message. The request has your message, the proposed wiring, the mistakes and the pins of
  the parts, but no history. The proposed code is only in it if new parts have open pins, because it says
  which pins of the board they belong to. Without code it is about 3 KB.
- The answer has only what changes, and its summary is added to the reply. It counts only if it leaves fewer
  mistakes or makes a refused reply usable, keeps every new part and connection (a part can get another ID),
  leaves your own parts and wires alone and fits the pins in the proposed code. Otherwise the first reply stays as it was.
- There is no request for more than 200 changes, if the code would have to change too, or if the reply takes away
  something that your circuit does not have.
- A wire that is listed twice, and in an empty circuit also such a removal, is left out without a request.
- Antigravity gets it as the next message of its own conversation. Its private copy keeps the code that it
  edited, and only the wiring of its answer counts.
- External apps see the error and can try again themselves.

`placement_replies` runs these checks on the replies that `placement_circuits` saved, without any request, and
saves what it would send. With `SIFLUX_ASSISTANT=claude` or `codex` it does send that, so ask first. Without
it, corrections from the last time are judged again. A usable circuit can still be the wrong one, so read the
corrections too.

## Calculated circuits

Assistants get numbers from the [circuit check](simulation.md#circuit-check)
instead of estimating them.

- **Every request** about a circuit carries its voltages, currents and exceeded
  limits. This costs no extra request.
- **Before it answers**, an assistant can ask what a circuit would do: other
  states, other values or other wiring. One question compares up to 8 cases.
  SiFlux calculates a copy and sends the result in another request. Nothing of
  the question applies.
- **After every change** of the wiring, SiFlux compares the circuit with the one before. New problems show in the
  bar above the wiring, with the currents before and after when you point at them.

One message causes at most two such extra requests. **Edit → Preferences… → Assistant →
Calculate before answering** turns them off, and the one for a mistake too. The last
request offers no calculation, and a reply that still asks for one is refused.
Values are calculated with ideal parts and never prove that a circuit is safe.

## Edits

Edits of the chat and of [external apps](#mcp-bridge) work the same way. They go into the editor at once and
unsaved. Another edit goes on top of the last one.

- **Code**: new lines are green, and the old ones stand above them in red. Newly
  created files show all lines in green, and undoing them (**Undo**, **Undo all**,
  **Ctrl+Z**, or **Edit → Undo last AI change**) removes the file cleanly.
  **Keep** or **Undo** each change there.
- **Wiring**: new parts and wires are green, changed ones blue, and removed ones stay visible in red. The bar
  above the wiring says how much changed, and warns of new problems. You can go on editing meanwhile.
- **Keep all** and **Undo all** in the bar above the code or the wiring are for every file and the wiring. During a
  build or run, changed wiring has to wait for **Undo all**.
- What you change in between is yours. It gets no marks, and **Undo all** leaves it alone, except for your wires
  to a part that goes away again.
- **Next** leads through all files and the wiring.
- **Ctrl+Z** undoes edits too. **Edit → Undo last AI change** takes back a whole reply, as long as
  you changed nothing since.
- Your trust in a project stays, so the next build does not ask again.

## Backends

| Backend | Connection | Minimum | Sign-in |
| --- | --- | --- | --- |
| Codex (default on Linux) | `/usr/lib/openai-codex/bin/codex` | 0.177.4 | `codex login` |
| Claude Code | `/usr/lib/claude-code/claude` | 2.1.353 | `claude auth login` or `ANTHROPIC_API_KEY` |
| Antigravity | `/usr/bin/agy` (`agy acp`) | 1.6.1 | `agy login` |
| OpenCode | `/usr/lib/opencode/opencode` (`opencode acp`) | 2.6.4 | its own configuration |
| GitHub Copilot | `/usr/lib/github-copilot-cli/copilot` (`copilot --acp`) | 1.0.129 | `copilot login` |
| Ollama | `127.0.0.1:11434` | | none |
| LM Studio | `127.0.0.1:1234` | | none |
| Anthropic | `api.anthropic.com` | | API key |
| OpenAI | `api.openai.com` | | API key |
| Gemini | `generativelanguage.googleapis.com` | | API key |
| OpenRouter | `openrouter.ai` | | API key |

Windows and macOS offer only the local servers and API services so far,
starting with Anthropic. Command-line clients are separate packages. SiFlux
launches only those fixed, root-owned binaries, never bundles one and never
reads or handles their credentials.

### API keys

A key goes only to the listed HTTPS address. It stays in memory until SiFlux
closes, unless you tick **Remember**. Then the password store of the system
keeps it:

| System | Store | Entry |
| --- | --- | --- |
| Linux | Secret Service, for example GNOME Keyring or KWallet | `application` is `siflux`, `provider` is the service |
| Windows | Credential Manager | `SiFlux/` and the service |
| macOS | Keychain | `SiFlux`, the account is the service |

- **Encryption** is up to the store. GNOME Keyring writes a keyring without a
  password as plain text, and some systems set it up like that. The key window
  then says **Not encrypted**. Give the keyring a password, for example in the
  app Passwords and Keys.
- A new key replaces the older ones of its service in every keyring. It counts as
  remembered once the store has it. If SiFlux closes before that, the older key
  goes as well, and you add the new one again.
- The preferences only list which services have a remembered key. SiFlux reads a
  key when the chat first shows its service, so a locked store asks for its
  password only then.
- **Remove key** stops using a key at once. If the store does not delete it,
  SiFlux says so and tries again at every start.
- Without a password store **Remember** is off. Nothing falls back to a file.
- Keys that an earlier version saved as plain text in `.rust-api-keys.json` move
  to the password store at the next start, unless it has one for that service
  already. Copies in backups or a synced folder stay, so replace a key that was
  in one.
- An encrypted store protects copied files. Other programs that run as the same
  user can still ask it for the key or watch the desktop bus.

| Limit | Codex | Other clients | Local servers | API services |
| --- | --- | --- | --- | --- |
| Total time | 120 s | 10 min | 15 min | 10 min |
| Without data | | | 5 min | 2 min |
| Event stream | 1 MiB | Claude Code, OpenCode & GitHub Copilot 16 MiB, Antigravity 32 MiB | 16 MiB | 16 MiB |

### Confinement

Each client runs directly in a fresh private directory with a cleared
environment and its own process group. Landlock (ABI 3, Linux 6.2 or newer)
lets it execute only its own binary and loader. Network access is not
restricted. A failed request never retries with weaker restrictions.

| Access | Paths |
| --- | --- |
| Read | `/usr`, `/etc`, the target of `/etc/resolv.conf`, `/proc`, `/dev/urandom`, `/dev/random` |
| Read and write | The private directory and `/dev/null` |
| Codex | `~/.codex` |
| Claude Code | `~/.claude`, `~/.claude.json`, an absolute `CLAUDE_CONFIG_DIR` |
| Antigravity | `~/.gemini`, and connects to the session D-Bus socket for its keyring sign-in |
| OpenCode | Read `~/.config/opencode`; write its data, cache and state directories |
| GitHub Copilot | `~/.copilot`, `~/.cache/copilot`, and connects to the session D-Bus socket for its keyring sign-in |

- **Claude Code** runs without tools, settings, MCP servers or saved sessions.
- **OpenCode** runs through ACP and may only read a private copy of the shared
  files; any permission request is declined and the temporary session is deleted
  afterwards. The read-only tools stay because its free tier refuses agents
  without any.
- **Antigravity** edits a private copy with its own tools. SiFlux turns the
  difference into an ordinary proposal and declines other permission requests.
- **GitHub Copilot** runs through ACP with tools, built-in MCP servers, custom
  instructions and telemetry disabled, and declines any permission request.

### Provider terms

Checked 2026-12-21 (Anthropic, OpenCode), 2026-12-22 (Google) and 2026-12-28
(GitHub). Recheck before any release or change to an integration.

- **Claude Code**: users may sign in to the unmodified binary with their own
  plan or key ([terms](https://code.claude.com/docs/en/legal-and-compliance)).
  An app may not offer Claude login, touch its credentials or route requests
  for other users. SiFlux refuses environment sign-in tokens.
- **Antigravity**: the unmodified harness may be wrapped through ACP
  ([terms](https://antigravity.google/terms), section 6). Using its tokens
  elsewhere or as a raw model proxy is prohibited.
- **OpenCode**: free models require OpenCode itself and may use your data
  ([Zen](https://opencode.ai/docs/zen/)). Never connect it to a Claude plan.
- **Gemini API**: without billing Google may use and review prompts. The API
  [terms](https://aistudio.google.com/docs/terms) require age 18+ and the paid
  tier for apps offered in the EEA, Switzerland or the UK.
- **Codex**: use an eligible account and follow workspace policy
  ([authentication](https://developers.openai.com/codex/auth/)).
- **GitHub Copilot**: GitHub documents `copilot --acp` for third-party editors
  and tools ([ACP guide](https://docs.github.com/copilot/how-tos/copilot-cli)).
  Each user signs in with their own Copilot subscription via `copilot login`,
  and organization or enterprise policies apply.

### Models

Codex, Claude Code, Antigravity and GitHub Copilot list their own models when
selected, without sending a prompt. A short built-in list is used if that fails,
and opening the model list tries again. For Ollama, LM Studio and OpenCode,
opening it always checks for new or removed models.
Local servers and API services are listed the same way; services need a key
first. Ollama hides remote and embedding models.

Until you pick a model, SiFlux follows the default Codex, Claude Code,
Antigravity, OpenCode or GitHub Copilot reports and shows its name. Codex,
Antigravity, OpenCode, GitHub Copilot and Ollama also report thinking levels
when a model supports them (Ollama reports **Off**/**On** or named levels from
`/api/show`). Other models with levels start at Medium (or On), or the closest
level they accept, and SiFlux sends the level it shows. Models without levels
show none. **Default** appears only while the client's list is unavailable or
does not name its default.

Antigravity, OpenCode and GitHub Copilot report their models and thinking levels
for an open session. SiFlux opens an empty one and closes it (deleting it from
Antigravity's and OpenCode's history).

## Chat history

Chats are plain text in `.siflux-chats/<project>/` in the sketchbook, never in
the project. SiFlux keeps the last 128 of each project plus pinned ones. Each
reply also keeps what it changed and whether exactly that version was built,
with the first error. Assistants never receive this. Complete project files,
keys and approvals are not stored. Attached images are stored as deduplicated
sidecar files under `.siflux-chats/<project>/images/<sha256>.<ext>` (only
lightweight metadata is saved in the chat file) and unreferenced image files are
removed when chats are deleted or pruned. Turn saving off in Preferences.

Projects that were never saved share one list. **File → New sketch** and **New
circuit** delete it, except pinned chats. Saving a project first keeps its chats.

## MCP bridge

External apps such as Claude Desktop or Cursor can read, change, build and
simulate the open project, and upload it if you allow that. You can [undo](#edits) each change.
The chat stays in that app.

1. Open the provider menu above the chat, choose **Claude Desktop, Cursor…** and turn
   on the switch at the top. **Edit → Preferences… → Assistant** leads there too.
2. Use **Copy setup** and add the entry to the app's MCP settings. It
   runs `siflux mcp` over stdio, so keep the binary at that path.
3. Choose **Allow** in the bar that appears at the top of SiFlux on the app's
   first call. Access lasts until it disconnects or another project opens. The bar
   doesn't appear if you [allowed that](#what-apps-may-do) for all apps.

The bar stays until you decide. If the call timed out meanwhile, ask the app
again. The app chooses its own name, so its icon there proves nothing.

The window lists the apps that made a request and what each may do. While external apps may connect,
the status bar says so and opens the same window.

| Tool | Effect |
| --- | --- |
| `get_project` | Board, project files, wiring, part and pin lists, revision |
| `analyze_circuit` | Voltages, currents and exceeded limits of the wiring, or of a change to it. Changes nothing |
| `change_project` | Changes or creates project files (via targeted edits or full replacements) and wiring at once, unsaved. Returns the new revision. Refused for stale revisions, or while a dialog, the chat or a run is busy |
| `run_project` | Builds the project, or simulates it for 1 to 60 seconds, and returns [the result](#builds-and-simulations). Refused while a dialog, the chat, a run or an upload is busy |
| `upload_project` | Checks the project, [uploads](#uploads) it once you allow that, and returns what the board printed. Refused when `run_project` is |

The first `run_project` asks in the bar whether you trust the project. **Don't
trust** counts until the app reconnects. SiFlux can't see the messages in another
app, so it doesn't count tries there. **Stop** ends each run. A run that takes
longer than 50 s answers that it is not done yet, and the same call again gets the
result.

`upload_project` shows a bar at the top of SiFlux from the first check until the result.
**Allow**, **Once** and **Skip** work as [in the chat](#uploads), but only for this app. The
permission also ends when the app disconnects. SiFlux can't see how often the app tries, so watch the
bar. **Stop** in it ends the upload. While an app may upload, the status bar says so. Click that
and then **Stop uploads** to take the permission back.

No tool sends anything else to a board, picks a port or reads other files. The
window listens on a private local endpoint — `$XDG_RUNTIME_DIR/siflux/bridge.sock`
(mode 0600) on Linux, `~/Library/Application Support/SiFlux/bridge/bridge.sock`
(mode 0600) on macOS, or a per-user named pipe (`\\.\pipe\siflux-mcp-…`) on
Windows — and checks the peer's user. Any program running as you can still ask
for access. Limits: two clients, 2 MiB requests, 4 MiB answers, 170 s per call.
MCP versions 2025-03-26, 2025-06-18, 2025-11-25 and 2026-07-28.

### What apps may do

The window **External apps** has three permissions. They count for every app, and SiFlux
remembers them. All are on **Ask** at first. What waits for an answer goes on once you close
the window.

| Permission | Ask | Allow |
| --- | --- | --- |
| **Edit project** | You allow each app, until it disconnects or another project opens | Every app that connects can read and change the open project. Going back to **Ask** ends the access of all apps and what they run |
| **Build and simulate** | SiFlux asks before the first build of a project that you don't trust yet | A project that you made since SiFlux started builds without a question. SiFlux still asks about one that you opened, that another program changed, or that has a library with include-path warnings. It also asks if the system can’t [limit builds](desktop.md#building) |
| **Upload to a board** | You allow each app, until you unplug the board | [Uploads](#uploads) start by themselves, on the board that you chose in the toolbar |

With **Upload to a board** on **Allow**, SiFlux still simulates the program, checks the circuit
and shows each upload with **Stop**. It asks for one click

- after an upload failed or you stopped one
- if no board is chosen in the toolbar, for example after you started SiFlux or unplugged the board.
  A board with a USB serial number of its own stays chosen
- if the circuit has too many states to check them all.

**Preferences → Boards → Ask before upload and serial** goes first. **Allow** means any program
that runs as you, since an app chooses its own name.

## Verified so far

All backends have offline tests with scripted replies. Live, validated project
edits have run on Codex, Claude Code (plan), OpenCode (`big-pickle`),
Antigravity and Ollama (`qwen3.5:4b`). The same Ollama model also asked for a
calculation and used its result. Codex corrected mistakes of the kinds that it makes itself, and Antigravity a
missing wire. A keyed Gemini reply was confirmed by the user.
Still open: calculations with the other backends, LM Studio, keyed Anthropic,
OpenAI and OpenRouter replies, an API-billed Claude Code reply, larger projects,
and Claude Desktop or Cursor against a running window.

Opt-in live tests use your signed-in accounts and are ignored by default:

```sh
cargo test -p siflux --offline live_ -- --list
cargo test -p siflux --offline installed_clients_start -- --ignored
```
