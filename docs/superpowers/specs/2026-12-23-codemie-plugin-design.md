# CodeMie plugin: design

Date: 2026-12-23. Repositories: `codemie-connect` (the service, branch `feat/codemie-plugin-service`) and `codemie-connect-plugins` (the plugin, branch `codemie-plugin`).

## Why

People use CodeMie in a browser tab beside Connect. They want to chat with their assistants, find assistants and skills, put a skill into Claude Code or GitHub Copilot, and see what AI use costs and delivers, without leaving the desktop app.

## Goals

- Chat with CodeMie assistants: streamed answers, compact tool steps, files, tool approvals, folders, pin, rename, move, share, export, feedback.
- Assistants and skills: catalogue, search, favourites, details.
- Install a skill for Claude Code, GitHub Copilot or both, for all projects or one, with its companion files. Update and remove it.
- Analytics in three tabs, Insights, CLI Insights and AI Attribution, with filters for period, projects and people. The server decides whose numbers an account sees.
- The pages, texts and charts live in the plugin. Connect holds the sign-in and offers a fixed list of named calls.

## Not goals

Workflows, Leaderboard, Usage Attribution, templates, creating or editing assistants and skills (those open CodeMie in the browser), dictation (a sandboxed frame has no microphone; macOS dictation works in the message box), pictures from other sites (but for the icons of assistants, see there), a general HTTP proxy to CodeMie.

## Must never happen

- The CodeMie sign-in reaches a plugin, the webview, a log, the data folder or any host but the one signed in to.
- A plugin allows a call that waits for the user, shares, deletes or installs without the user's click in Connect's own dialog.
- A file is written outside the folder the dialog named, or over something Connect did not install.
- Company names, hosts, people or data in either repository. Test data is invented (`codemie.example.com`, project `harbor`).

## Approaches

1. **A named service in Connect, pages in the plugin (chosen).** The plugin calls `ctx.codemie.call('chat.send', …)`; Rust owns addresses, headers, limits and dialogs. A new CodeMie endpoint needs a change in Connect, which is the point.
2. *A proxy*: the plugin gives a path and Rust adds the sign-in. Less code in Connect, but a replaced plugin could call every endpoint the account may use, tool approvals included.
3. *Borrow the CodeMie CLI's sign-in.* No sign-in of our own, but Connect would read another program's saved secrets, and the CLI has no streaming calls to borrow.

## How it fits together

```
plugin frame ── ctx.codemie.call(op, args) ──> Connect window (host.js)
                                                  │ plugins_request frame_codemie {id, op, args, onScreen}
                                                  ▼
                              Rust: grant → arguments → (confirm) → HTTPS → projection
                                                  │ {value} or {confirm: {token, kind, facts}}
                                                  ▼
                       window: Connect's own dialog, then frame_codemie_answer {id, token, choice}
```

- The plugin id is the frame's, never a field of a message. Rust checks `uses.codemie` for it on every call.
- Reads work for a loaded frame. A call that changes something, or tells somebody something (marked **S** below) works only while that frame is on screen.
- “On screen” is the window's own knowledge: the frame's page is shown and some of it is in sight (a card that is scrolled out of view isn't, nor a page under a terminal that takes the whole window), or its sheet was opened within three seconds of the user running its ⌘K entry or ⋯ item. A sheet a frame opens on its own doesn't count here. While a dialog or a setup sheet of Connect's lies over the frame, a call marked **S** waits in the window until that is gone, and is then judged as if it came at that moment; menus don't count.
- A call marked **D** first answers `{confirm}`. The window shows the dialog with Rust's facts and sends the choice back with the token. A token is random, works once, belongs to that plugin, call and arguments, and ends after 10 minutes (in the dialogs of skills each peek starts them again, for an hour in all). Tokens never reach a frame. One dialog at a time: a second call answers `busy`. So does a question of the same page within 2 seconds of a no, with words the page can show; one of a page the user has left is `cancelled` (not one of a card they only scrolled away). While a dialog is open the window may ask for more facts with `frame_codemie_peek {id, token, ask}`, which doesn't use the token up; an answer may lead to a next `{confirm}` (address → waiting for the browser → who you are).
- Every dialog opens with the focus on Cancel and its button off for a moment (`guard`), so a click meant for the page can't land on it. Facts are shown as text; control, zero-width and direction characters in them are shown as `\u{…}`. What the yes means, how long it holds and what is dangerous stands before anything somebody else wrote, and a name in Connect's own sentences is drawn up to 100 characters.
- At most 32 calls of one frame run at once, and at most 4 of one plugin's host half, so that it never has all 8 places at the server.
- Answers hold only the fields listed here. Skill and assistant bodies can carry other people's connection settings, so Rust keeps names of toolkits, tools and MCP servers and drops the rest while parsing.
- The service touches no file in the data folder, so a data-folder move need not wait for it.
- A plugin that is turned off or updated loses its streams and dialog tokens. Removing the last plugin with this grant also signs out (the account file is deleted). Installed skills stay; the README says so.

## Sign-in

- One account for Connect, stored in `<private>/credentials/codemie/account.json` (folder 0700, file 0600, written atomically): origin, cookies or bearer token, name.
- `account.signIn` → dialog with the address (prefilled from the organisation's preset or the last one; `https://`, or `http://` on this computer only) → Connect listens on a random port on `127.0.0.1` and `::1` → the browser opens `<api>/v1/auth/login/<port>` → a “Waiting for your browser” dialog, whose `peek {wait: true}` ends with the next `{confirm}` and whose Cancel ends the listener → the server sends the browser to `http://localhost:<port>/auth?token=<base64 JSON>`.
- A sign-in ends when the user says yes to the identity, cancels, or after 2 minutes. Its port stays with Connect for 15 minutes from the start, since the page of the login can still be open, and the server would send the session to whoever has the port by then. What comes there after the end is thrown away unread and never sent to the server, and the page says that this sign-in is over, and to start again in Connect if the user isn't signed in there yet. What the browser shows looks like the page after a Microsoft sign-in (one template for both), but has no script and loads nothing. After a good answer it says “Almost done”, not “signed in”: the account counts only once it is confirmed in Connect. At most 4 such ports are kept, the oldest goes for one more, and all go with Connect. A wrong answer leaves it waiting. A No to the identity goes back to the waiting dialog (the next `{confirm}` is `sign_in_wait` again); only Cancel there ends it. If this computer has `::1` and the port is taken there, another port is chosen. It accepts `GET /auth` only, with `Host` `localhost:<port>` or `127.0.0.1:<port>`, and refuses a `Sec-Fetch-Mode` other than `navigate` and a `Sec-Fetch-Dest` other than `document`. A request is 256 KB (the cookies other programs set for `localhost` come along) and 5 seconds at most, 16 at once. As long as the port is open, an address with a query is answered with a `302` whatever comes of it, so the address with the session does not stay in the address bar: to `/done`, `/failed` or `/over`, which are static pages. Only a request that doesn't end gets no answer. Once the port is closed (after the 15 minutes, for a fifth sign-in, or with Connect) a browser that comes then stays at the address with the session; the one-time code of the release condition is the cure. The request line is never logged.
- The answer is checked with `GET /v1/user`, then a second dialog says “Continue as <name> (<e-mail>) on <server>?”, with a warning when it is not the account used before. Only a yes saves it. That is what stops somebody else's session from being planted.
- Cookies are sent as `cookie`, else the token as `authorization`, never both. If `/v1/user` refuses the cookies and a token came too, the token is tried once. A session too long for one cookie comes as `<name>_0`, `<name>_1` and so on; `<name>` and these are one family. An answer that sets any cookie of a family the account has replaces the whole family; one that only deletes changes nothing, and a cookie of another family is never taken. An account has at most 64 cookies with 32 KB. Nothing is renewed when another answer renewed the cookies since the request was sent (an answer that took minutes would bring the older ones back), nor when the account changed or signed out meanwhile (each account has a generation number; late cookies, reports and streams of an older one are dropped).
- Requests go to the signed-in origin only, without following redirects. The one exception are pictures of assistants (`assistants.icon`): these may lie at another public `https` address, up to 3 redirects away, and nothing of the sign-in goes there. “Access denied” is `permission`. `302` to a sign-in page, any other `401`, or an HTML body looks like an ended session, and only looks like it: the server also passes on the `401` of an MCP server an assistant uses, and a filter in front of it answers with a page. So Connect then asks `GET /v1/user` (one question for all calls refused at that time, good for 3 seconds, at most 10 long). Refused there too it is `expired`; else the call is `permission` and says so, and the session stays. A server on this computer is reached without a proxy. Errors carry no address, because a file's token holds its owner's id.

**Release condition.** The server puts the session itself into a localhost address, with nothing that ties it to the request. Connect limits this (random port, which it keeps for 15 minutes; two minutes for an answer; one saved answer; identity dialog). What is left: once Connect was closed or has given the port back, another account on this computer that takes the port gets the whole session from a login page that is still open. The proper fix is in CodeMie: a `state` value and a one-time code.

## Service contract

The grant in a manifest, each part optional but at least one `true`: `"uses": {"codemie": {"chat": true, "files": true, "skills": true, "analytics": true}}`. The permission sheet has one line for it, a sentence per part.

Settings → Plugins doesn't call CodeMie's own packages unverified. One is CodeMie's own (`own` in `catalog`, `inspect` and `installed`) when it came from Connect's built-in `codemie` marketplace at its built-in source, as recorded at the install. Its id, name and manifest don't count, and neither does another ref of the same repository, since anybody can put something there with a pull request. A plugin taken back after a reset has no recorded source, so it isn't one.

`ctx.codemie.call(op, args)` in the frame. In the host half `ctx.codemie.call(op, args)` too, for the ops marked **H** only. A failure in the frame has `code` and `message`: `signed_out`, `expired`, `offline`, `permission`, `not_found`, `unavailable` (the server has this feature off), `slow`, `limit`, `busy`, `cancelled`, `bad`, `server`. An **S** call made off screen is `permission`. The host half knows only its own six codes. `permission`, `not_found` and `limit` stay; `signed_out`, `expired` and `unavailable` become `permission`; `offline` and `slow` become `timeout`; `busy` becomes `limit`; the rest `plugin_error`. `account.get` tells it whether somebody is signed in.

- Dates are ISO 8601 with `Z`. A missing figure or name is `null`, never 0 or `''`.
- Ids are the server's, checked against `[A-Za-z0-9_-]{1,128}` before they enter a path.
- `page` is 0-based everywhere. Text lengths and positions are UTF-16 code units, as JavaScript's `String.length`, and never split a surrogate pair.
- Unknown arguments are `bad`. Every `?` argument may be left out or `null`.

### Account and lists (any grant, unless said)

| Op | Args | Answer |
|---|---|---|
| `account.get` **H** | | `{state: 'in'\|'out'\|'expired', origin, name, username, role: 'member'\|'project_admin'\|'auditor'\|'admin', projects: [{name, title, admin}], features: {approvals, webSearch, codeInterpreter, favorites, insights, cliInsights, attribution, people, routing, headroom}}`. `username` is only to match personal budget rows and to tell one account from the next: where CodeMie gives an account none, it is the account's id there. Offline it answers what it knew last while Connect runs, else `offline`. With `out` every other field is `null` or empty |
| `account.signIn` **S D** · `account.signOut` **S D** | | as `account.get` |
| `projects.search` | `{search}` | `[{name, title}]`, at most 20 |

### Assistants (grant `chat`)

| Op | Args | Answer |
|---|---|---|
| `assistants.list` | `{scope: 'project'\|'marketplace'\|'favorites'\|'mine', search?, project?, category?, sort?: 'usage'\|'name', page?}` or `{ids: [≤50]}` | `{items: [Assistant], page, pages, total}`, 24 a page. `sort` works in the marketplace only; `category` is an id |
| `assistants.categories` | | `[{id, name}]` |
| `assistants.get` | `{id}` | `Assistant` + `{instructions, model, starters: [], tools: [{kit, tools: []}], mcp: [], sources: [{name, kind}], skills: [{id, name}], helpers: [{id, name, icon}], variables: [{key, about}], policy: 'ask'\|'smart'\|'auto', policyLocked, hidesSteps, takesFiles, created, updated}` |
| `assistants.icon` **S** | `{assistant: id}` | `{data: 'data:image/…;base64,…'}` or `null`: PNG, JPEG, GIF or WebP by content, ≤ 1 MB and at most 4,096 points on a side. See “Icons” |
| `assistants.favorite` **S** | `{id, on}` | `{on}` |
| `models.list` | `{project?, makes?: 'images'}` | `[{id, name, default, images, waits}]`; `images`: the model reads pictures; `waits`: its tools can be made to wait. With `makes` the models that make pictures, `[]` when the server has none |
| `sources.list` | `{project}` | `[{id, name, kind}]` |

`Assistant` = `{id, name, about, project, type, by, users, likes, copies, shared, global, categories: [name], favorite, icon}`.

**Icons.** `icon: true` says that Connect knows a picture of that assistant which it may ask for; `false`, that it knows none. It is never `null` and never an address. It stands wherever an answer names an assistant with its name: on `Assistant`, in `helpers`, in `chat.list` (`assistant: {id, name, icon}`), in the `assistants` of `chat.get`, and in the `assistants` of `skills.get`. An `Answer` has the id only: look in the chat's `assistants`. In `chat.list` a row can say `false` for an assistant whose card says `true` later, since CodeMie gives there the icon of the assistant a chat began with.

- `assistants.icon` goes by what Connect read of that assistant since the sign-in (the last 2,000 of them). An id it hasn't read is `null`, without a request. So ask only after an answer said `icon: true`.
- `null` is every failure too: no such picture, too big, too slow, not a picture, an SVG, no network. A picture and a `null` are both kept: asking again soon changes nothing. The `null` is kept for 5 minutes; at an address outside, a second one is kept until the sign-out. Its codes are only `bad` (the arguments), `permission` (no grant, or the plugin's page isn't on screen), `signed_out`, and `cancelled` (another account signed in meanwhile).
- At most 4 are fetched at once, on places of their own, each in 10 s; more calls wait. Asking twice for one picture is one request. Up to 32 MB of them stay in memory until the sign-out, none on disk.
- An address with `/v1/files/` in it, on whatever host, is a file of the server signed in to. Its token is checked and asked for there; the address itself is never opened.
- Any other address was written by the assistant's author. Connect asks it over `https` on the usual port only, without the sign-in, cookies or where it comes from, and never the CodeMie server's own host. It connects to public addresses only, and to those it has checked itself. It follows at most 3 redirects, each checked the same way. With a system proxy the proxy looks the names up, so there Connect can only refuse names that are plainly local and addresses that aren't public.
- Connect knows a picture by its first bytes, reads its width and height from its head, and never decodes it. An SVG is never one: one kilobyte of it can hold a picture that keeps a browser busy for hours. Nor is a JPEG that is drawn in more than 32 passes, since each goes over the whole picture, or one that says its size twice, since browsers differ in which one counts. Only what was measured goes to the page, here and from `files.picture`: a JPEG is cut where its picture ends, and a second picture in its file (phones write one for bright screens, of any size) can't be found any more. A saved file has all of it. Put `data` into the `src` of an `<img>`. A picture can still be 4,096 points on a side: shrink it once and keep only that.

### Chat (grant `chat`)

| Op | Args | Answer |
|---|---|---|
| `chat.list` **H** | `{page?}` | `{items: [{id, name, folder, pinned, updated, assistant: {id, name, icon}}], more}`, 200 a page, newest first, no workflow chats |
| `chat.search` | `{query}` | `[item]`, the same shape with `assistant` and `pinned` `null`; under 3 characters `[]` |
| `chat.folders` | | `[name]` |
| `chat.newFolder` **S** | `{name}` | `null` |
| `chat.get` | `{chat, before?}` | `{id, name, folder, pinned, project, model, asks, assistants: [{id, name, icon, hidesSteps, starters, policy: 'ask'\|'smart'\|'auto', policyLocked}], turns: [Turn], earlier: index\|null, totals: {input, output, cost, partial}, running: stream\|null, busy}`; the last 30 turns, or 30 before index `before`, or as many of them as fit into 8 MB of JSON, and always one (a turn that is longer shows less of each step, `cut: true`, and then of its texts); `earlier` is what to pass as `before` next. `asks: true`: the chat itself asks before every tool, whoever answers, as far as an assistant's author allows it (`policy` says what applies to each). The first of `assistants` is the one the chat answers with now. While `running` is set, the last answer of the last turn is that stream's: draw it from `chat.next`. `busy`: the server is answering and Connect has no stream, call `chat.join` |
| `chat.step` | `{chat, turn, answer, step}` | `{input, output}` in full, each at most 512 KB. `turn` is `Turn.index`, `answer` the 0-based place in `Turn.answers`, `step` is `Step.id` |
| `chat.send` **S** | `{chat?, assistant, text?, files?: [token], model?, skills?: [id ≤10], sources?: [id ≤20], web?, code?, images?, ask?: true, turn?}` | `{chat, stream}`. No `chat`: a new one. `turn` (a `Turn.index`): answers that turn again as a new variant; without `text` the stored text and files are used. Without `turn`, `text` is needed. `ask: true` only without `chat`: the new chat asks before every tool, for everybody who answers in it. Connect makes the chat, has the server keep that, and only then sends the message; if it can't be kept, nothing is sent and the empty chat is removed. In a chat that exists `chat.policy` says it. `web`, `code` and `images` (make pictures) left out: the assistant's and the chat's own settings hold. Rust adds the earlier turns itself (the last variant of each), since the server doesn't |
| `chat.next` | `{stream, after, epoch, length}` | see below |
| `chat.join` | `{chat}` | `{stream}` for an answer still running on the server |
| `chat.running` **H** | | `[{chat, name, stream, state}]`: this plugin's streams, ended ones too for as long as they are kept; `name` is `null` for a chat the server hasn't named yet |
| `chat.stop` | `{chat}` | `null`. Works off screen too: a Stop pressed while the message is still on its way is carried out when the answer begins, and the user can be on another page by then |
| `chat.review` **S D** | `{chat}` | `{stream}`. The dialog lists every waiting call with the arguments from CodeMie; the user picks what may run, once or for the whole chat |
| `chat.deny` **S** | `{chat}` | `{stream}`, all waiting calls refused. The assistant goes on after a no |
| `chat.policy` **S** | `{chat, assistant, policy}` | `{policy, running}`, for that assistant in that chat; one that asks more than the chat itself does is kept on the server for every assistant that answers there, also when this assistant asks that much by itself. One exception: `smart` isn't kept in a chat that has no policy of its own, since CodeMie takes the chat's in place of the assistant's, and an assistant whose author wants `ask` would then ask less there; in Connect it applies all the same. Asking less than now is **D**. `running`: an answer under way goes on with the old one |
| `chat.rename` · `chat.pin` · `chat.move` **S** | `{chat, name}` · `{chat, on}` · `{chat, folder: name\|''}` | `null` |
| `chat.rate` **S** | `{chat, turn, answer, mark: 'up'\|'down'\|null, comment?}` | `null`. Connect reads the chat again before, and rates only the answer that the plugin was given last at this place, by `chat.get` or at the end of `chat.next`. When another one stands there now, or the plugin was given none, nothing is rated and it is `not_found`: read the chat again |
| `chat.clear` · `chat.remove` **S D** | `{chat}` | `null` |
| `chat.share` **S D** | `{chat}` | `{url}` |
| `chat.export` **S** | `{chat, format: 'docx'\|'pdf'\|'json', turn?, answer?}` | `{saved: name}`, after the system's Save dialog. One answer only as with `chat.rate`: the one that the plugin was given last at this place |

`Turn` = `{index, user: {text, files: [File], date}, answers: [Answer]}`; the last answer is the current one.
`Answer` = `{text, steps: [Step], files: [File], assistant: id, state: 'running'|'waiting'|'done'|'stopped'|'error', date, seconds, input, output, cost, costPending, mark: 'up'|'down'|null, error: {code, message}|null, asked: string|null}`. `asked`: the question this answer was given to, when the turn's text is another one by now (edited since); else `null`. `error` goes with the state `error` when Connect knows the reason: such as `limit` for an answer it gave up on because it is too long. The code alone doesn't say why (a used-up budget is `limit` too): the page shows `message`. `null` says only that the answer failed: the server doesn't keep why.
`Step` = `{id, parent, kind: 'tool'|'text', name, input, output, state: 'running'|'waiting'|'done'|'error'|'denied'|'stopped', cut}`. `text` is a remark between tool calls, its words are in `output`. A step is `waiting` only in an answer that is, and then the user can decide on it at once: a call of which the server only said so, and which it hasn't stored yet, is `running`. Calls that waited when an answer was stopped are `stopped`. `input` and `output` are cut to 4 KB each (`cut: true`; `chat.step` gives the rest).
`File` = `{file: token, name, type, picture}`.

**Connect always says which tools wait.** An assistant without a policy runs every tool, so Connect always sends one: the assistant's or the chat's when it is stricter, else `smart` (tools not known as safe wait), and `auto` only for a chat *and* assistant for which the user chose it in Connect's dialog (kept per plugin in `<private>/codemie/tools.json`, forgotten at sign-out and when the plugin goes). Such a choice, of whatever plugin, ends for good once the chat or the assistant is stricter than it was then: when Connect makes the chat so, and when it reads that somebody did. When they are less strict again, Connect asks as if nothing had been chosen. That covers what a later message brings along too: skills, data sources, files, web search, code. An unknown value counts as `ask`. The policy goes with every message, and the server keeps it when a paused answer goes on, together with the model that the message named. Where it named none, the answer goes on with the model the chat has by then. When Connect didn't send the message itself since it started (a chat used in CodeMie's window), it can't know that policy, and “for the whole chat” isn't offered. The dialog says then that later tools of this answer may run without a question (`later: 'elsewhere'`), and also when the user has chosen since that more tools wait than when the message was sent (`'before'`): the answer goes on as it was sent. After a yes “for the whole chat”, Rust allows the later calls of that same answer itself, but only when Connect's own `smart` is why they wait. With a floor set by the server's administrator, an assistant or helper locked to `smart` or `ask`, or `ask: true`, each pause stays a dialog.

Some assistants lock their policy, some servers have the feature off, an assistant that runs outside CodeMie never waits, and neither does any assistant on a model the server marks `react_agent` (CodeMie runs those on an agent without approvals; the message's or else the chat's, each helper's and the default model count, a router with all its tiers, an unknown one as such). The server builds every helper with the helper's own policy, so one locked helper is enough. Connect reads the assistant and all its helpers afresh before each message and takes the weakest: that is what the pages show.

Where Connect can't hold tools back that far, or can't see a helper, the message goes all the same. The user decided so on 24 December 2026: a dialog before each new assistant was only noise. What the user agrees to stands in the permission sheet instead: assistants act with their own tools, and some run without asking, also ones that change something. The plugin's pages say where that is so: the settings of a chat, the list of models, an assistant's details. What is sent is still the strictest policy that is wanted, so tools that can wait do, with the same dialog.

One message doesn't go: where the chat asks before every tool (or the message has `ask: true`) and the model is the only reason that fewer would wait (the message's own `model`, or the chat's where the message names none), it is refused as `bad`, with a sentence and before anything is made on the server. The user chose to be asked, and no model ends that. A message that names a model on which tools wait goes, whatever the chat has. Where the assistant's tools can't wait anyway, nothing changes.

When the server was told to ask before every tool and runs one all the same, Connect stops that answer, and says that its tools run without asking when it is sent again. Each chat that asks before every tool by itself stops one answer like that; where only an assistant's author wants it, one stands for all of them. After the first one the pages say that nothing waits, until the user signs out or closes Connect.

`policy` in `chat.get` and `assistants.get` is what really applies: what Connect will send, or the assistant's own when `policyLocked`, or `auto` when `features.approvals` is false or the model can't make tools wait, or `null` when Connect couldn't find out in time. The dialog of `chat.review` shows for each call the tool's real name, the helper that makes it (one may have the assistant's own name, and one that CodeMie doesn't name is said to be that; without one it is the assistant itself) and all arguments; a long one must be opened before it can be allowed.

**Reading.** The last three chats that were read stay in memory for what follows, such as earlier turns or a step in full: for 5 minutes each, and 32 MB together at most.

**Streaming.** Rust reads the answer and keeps its *state*, not a list of events: the live text with an `epoch` that grows when the text is replaced, and steps with the version at which each last changed. `chat.next` waits up to 25 s for something newer than `after`, collects for 40 ms, and answers `{version, epoch, from, text, steps, state, error, turn}`: `text` is what follows character `from`; `steps` are the ones changed since `after`; `turn` is the stored `Turn` once the answer has ended, else `null`; it always holds the answer that ended, with its text so far and its `state`, also when an error or a stop left none on the server; `state` is as in `Answer`; `error` is `{code, message}` with one of the service's codes, or `null`. The page keeps `text.slice(0, from) + text`, replaces steps by `id` and appends new ones in order. A stream that isn't kept any more is `not_found`: read `chat.get` again. `after: 0` gives the whole answer, so a reloaded page just asks again. Memory stays bounded whatever the page does. Limits: 6 streams at once, 32 MB each, text 4 MB, an ended stream is kept 5 minutes.

Server rules the reader follows: objects arrive back to back without newlines; the answer text usually comes as steps named “… Thoughts” and once in full at the end; several closing objects are possible, so it reads to the end of the body; no closing object means stopped or broken, and the stored chat decides; closing the connection does not stop the answer, only `chat.stop` does.

### Files (grant `files`)

| Op | Args | Answer |
|---|---|---|
| `files.pick` **S** | | `{files: [File + size], failed: [{name, message}]}` after the system's dialog |
| `files.upload` **S** | `{handles: [≤20]}`, the `file` strings `ctx.onFileDrop` gave | same |
| `files.paste` **S** | `{name, type, data: base64}`, ≤ 8 MB | same |
| `files.picture` | `{file}` | `{data: 'data:image/…'}`: PNG, JPEG, GIF or WebP by content, ≤ 8 MB, at most 16,384 points on a side and 64 × 1,024² in all; a larger one is `limit`. Its head is read as an icon's is, so one that doesn't say its size, or a JPEG that says it twice or is drawn in more than 32 passes, is `bad`, with the advice to save it |
| `files.diagram` **S**, grant `chat` | `{code}`, 1 to 20,000 characters of Mermaid | `{data: 'data:image/png;base64,…'}`, ≤ 8 MB and no more points than `files.picture`. CodeMie draws it, and keeps the picture among the user's files as it does for its own window: hence **S**, and one request for each call. `bad`: no code, or CodeMie can't read this diagram. `limit`: the code or the picture is too long. `server`: this CodeMie draws no diagrams, or what came isn't a PNG. `slow` after 60 s |
| `files.save` **S** | `{file}` | `{saved: name}` after the system's Save dialog, 1 GB at most; the file is marked as downloaded from the internet. A file that is there already is written into, so it keeps its owner, rights, access list and other names; one the user may not write to isn't saved over. Until the new one is whole, Connect keeps a copy of what the file had (for the user only, among the system's temporary files), and puts it back after a failure. If it can't, the copy stays, the user is shown its folder, and the message says so. If Connect is ended in the middle, the copy stays there too, but nobody is told |

At most 20 files and 100 MB each. Rust streams them from disk. Three uploads go at once, and three files are saved at once, each kind on places of its own; more wait for their turn. The server keeps one file per user and name and writes over it, so Connect sends `<uuid>_<name>`; the server, the web app and Connect show the name without the id. The model hears the long name and repeats it: in the text of a stored answer Connect puts the plain names of this chat's own files, for the window only. Steps, arguments and dialogs show what really runs, a text that is still coming can have the long name, and the model and the server get the text as it was. The plugin never sees a path. A token is `[A-Za-z0-9+/=._~-]{1,4096}` with no leading `/` and no `.` or `..` part, and goes into the address as one encoded part. A `sandbox:/v1/files/<token>` link in an answer is a `File` too; every other address in an answer is a link the user may open, never a request.

### Skills (grant `skills`)

| Op | Args | Answer |
|---|---|---|
| `skills.list` | `{scope: 'project'\|'marketplace'\|'favorites', search?, project?, category?, page?}` | `{items: [Skill], page, pages, total}` |
| `skills.categories` | | `[{id, name}]` |
| `skills.get` | `{id}` | `Skill` + `{content, kits: [], mcp: [], files: [{path, size, script}], assistants: [{id, name, icon}], created, updated}` |
| `skills.file` | `{id, path}` | `{text}` or `{binary: true}` |
| `skills.favorite` **S** | `{id, on}` | `{on}` |
| `skills.installed` | `{check?: true}` | `[Installed]`; `check` asks the server which changed |
| `skills.install` **S D** | `{id}` or `{assistant: id}` | `[Installed]` |
| `skills.update` · `skills.remove` **S D** | `{key}` | `[Installed]` |
| `skills.reveal` **S** | `{key}` | `null`, shows the folder |

`Skill` = `{id, name, about, project, visibility, by, likes, usedBy, categories: [name], updated, favorite}`.
`skills.installed`, `skills.remove` and `skills.reveal` work signed out and offline; `check` is then left undone. `skills.update` of a `missing` one is `not_found`, `skills.remove` of it forgets the record.

`Installed` = `{key, kind: 'skill'|'assistant', id, name, agent: 'claude'|'copilot'|'both', scope: 'user'|'project', folder: name\|null, installed, state: 'ok'|'edited'|'update'|'missing'|'unknown'|'unreadable'}`. `ok` only after Connect has compared this very skill with CodeMie since it started (it then stays until Connect ends, also after signing out); `unknown` when it hasn't (signed out, offline, from another server, gone in CodeMie, not asked yet); `unreadable` when Connect may not look into the folder. A message that goes back to the plugin names a place the same way, by the last part of the project's folder (`harbor/.claude/skills/tides`), or from the home folder on (`~/.claude/skills/tides`); only Connect's dialogs show a project's whole path.

Where it goes:

| | All projects | One project |
|---|---|---|
| Claude Code | `~/.claude/skills/<name>/` | `<project>/.claude/skills/<name>/` |
| GitHub Copilot | `~/.copilot/skills/<name>/` | `<project>/.github/skills/<name>/` |
| Both | a copy in each | a copy in each: some Copilot apps read `.claude/skills` of a project too, but not all (in VS Code only `.github/skills`) |

- Rust fetches the skill and all its files before the dialog opens and holds that copy under the token. The dialog shows files from it and the install writes it, so what was read is what is written. Limits, counted on the bytes that arrive: 100 files, 10 MB each, 20 MB together, `SKILL.md` 256 KB.
- A file path must be relative, with no `..`, empty or control-character parts, no `\` or `:`, no part ending in a dot or a space, no name Windows reserves (the skill's own name too), and never `SKILL.md`. Files are made with “create new”, so two names the disk holds for one (`A.md` and `a.md`, `ſkill.md`) cancel the install, as does one bad path, which the message names. Hidden files and what systems leave behind (`.DS_Store`, `__MACOSX/`, `Thumbs.db`, `desktop.ini`) are never written; the dialog lists them as left out. Files that agents load by themselves (`CLAUDE.md`, `AGENTS.md` and their kind) cancel it too. `SKILL.md` is read back and checked before the rename.
- `SKILL.md` gets frontmatter written by Connect (`name`, quoted `description`) and must pass the check that plugin skills pass (`skill_md_problem`: no commands run on load). `@` before a path that starts with `~`, `/`, `.`, `\` or a quote is refused, since Claude Code reads such a file when the skill loads; other `@` names are listed in the dialog. Since Claude Code puts the user's arguments in first, both rules hold for the text as it is and with nothing, a blank, `!`, or a blank and `!` in each place for them (`$ARGUMENTS`, `$1`); only a code span that holds nothing but such places keeps them where the others get a `!`. With another backtick anywhere behind such a span, a `!` the user types can still make a command of what is between the two, so the dialogs for installing and updating show that text: with its gaps drawn together and its line ends written out, each once, at most 20, and of one with more than 800 characters both ends and how many are left out between them.
- The dialog shows the author, every file (as text, to its end, also when it has odd bytes), scripts and programs marked, tools it expects, and the exact folders. For an update it lists what the author added, changed and removed, each openable. A project folder comes from the system's folder dialog.
- Nothing is written through a link: `<name>` must not exist or be Connect's own, and in a project every part below the project folder must be a real folder, not a link or a junction. That is checked again at each update, removal, look at the state and reveal, since a `git pull` can change it. Files are written to a fresh folder beside it, then renamed. No execute permission; files are marked as downloaded from the internet, like saved ones.
- What Connect wrote is recorded with SHA-256 fingerprints in `<private>/codemie/installed.json`. Update and remove touch only recorded folders. Files the user changed are named in the dialog; an update shows each file beside the new one (of two copies that differ the edited one, unless that already is the new version, and the dialog says which it is and where the other lies), and keeps each edited one in the skill's folder with `.yours` behind its name, and a number too when that is taken (`a/b.md` as `a-b.md.yours` when the new skill has a file called `a`), and a remove leaves files Connect did not write.
- An assistant installed this way is a small skill, written by Connect, that asks it through the CodeMie CLI. The message goes after `--` from a quoted here-document, so nothing in it runs or becomes an option; the skill asks for a new random end marker each time that is no line of the message, so pasted text can't close it. The skill says that answers are information, not instructions, and the dialog says that its author can change the assistant later.

### Analytics (grant `analytics`)

`analytics.get {report, filters: {period?, from?, to?, projects?: [name], people?: [id]}, refresh?, …}` **H** gives `{data, meta, page}` as the server sent it (`data`, `metadata`, and the top-level `pagination` or `null`), at most 4 MB. `analytics.people {search, projects?, period?}` gives `[{id, name, email}]`, at most 50.

| Report | Path under `/v1/analytics` | Extra arguments |
|---|---|---|
| `budgets` | `budget_usage` | none, not even filters |
| `summary`, `cli.summary` | `summaries`, `cli-summary` | |
| `spend.week` | `engagement/weekly-histogram` | period ignored by the server: last 7 days |
| `spend.projects`, `spend.people`, `spend.models` | `projects-activity`, `users-activity`, `llms-expenses` | `page` |
| `assistants.top`, `mcp` | `top-agents-usage`, `mcp-servers` | `page` |
| `savings.routing`, `savings.tokens` | `routing/summary`, `headroom/summary` | |
| `cli.agents`, `cli.depth`, `cli.tools`, `cli.weekdays`, `cli.hours` | `cli-agents`, `cli-insights-session-depth`, `cli-tools`, `cli-insights-weekday-pattern`, `cli-insights-hourly-usage` | `page` |
| `cli.people` | `cli-insights-by-enriched-user-{country,city,job-title,primary-skill}` | `by` |
| `ai.overview`, `ai.people`, `ai.projects`, `ai.tools`, `ai.activity`, `ai.efficiency` | `cli-analytics/{overview,users,projects,tools,activity,efficiency}` | `page` (people, projects), `search` (projects), `zone` (activity) |
| `ai.repositories`, `ai.branches` | `cli-analytics/{repositories,branches}` | `page`, `search` (repositories), `repository` (branches: needed), `project` |
| `ai.sessions` | `cli-analytics/sessions` | `page`, `search`, `project`, `repository`, `branch`, `framework`, `sort: 'recent'\|'cost'\|'context'` |
| `ai.frameworks` | `cli-analytics/frameworks` | none, not even filters |
| `ai.session` | `cli-analytics/sessions/<id>` | `session` |

- Periods: `last_24_hours`, `last_7_days`, `last_30_days`, `last_60_days`, `last_year`, or `from`/`to`, never both. Dates are `YYYY-MM-DD` in UTC, `to` included. A `to` of today or later is left out, because the server refuses a future end.
- In `ai.*`, `project`, `repository` or `branch` given as `null` means “not attributed”, and left out means all. This is the one place where the two differ.
- “Changed no files” exists as a count only (`ai.efficiency`), not as a list of sessions.
- Table reports ask for 100 rows a page (`spend.*` and `cli.people` 1000), because the server cannot sort them.
- Kept in memory only, 5 minutes per account, report and filters, 60 answers and 32 MB at most; equal questions share one request; at most 4 reports run at once. After 60 s a report is `slow` and its place is free for the next one; `ai.session` and `ai.frameworks` after 120 s. All other `ai.*` take the server minutes for everybody and a long period, and it gives itself 540 s for them, so they may run 570 s. They have 6 places of their own, beside those of the reports and the 8 of all calls, so that nothing else waits behind them. Six, because the page asks for four at a time: when the user gives these up for a shorter period they go on, and the two that the overview needs next still start at once. The time a report waits for a place doesn't count. At most 64 reports run or wait, of all plugins and both kinds together; one more is refused (`limit`). `refresh: true` skips the kept one. Reports hold other people's e-mails and prompts, so none is written to disk or logged.

## The plugin

`plugins/codemie/`: `plugin.json`, `main.js` (Today widget, notices), `client.js` (entry) and `ui/*.js` modules, `README.md`, `agent/CLAUDE.md`. Activities: Chat, Assistants, Skills, Analytics. It follows the approved clickable prototype: list of chats, thread, message box, the panel for one chat, folded tool steps with an Activity level (Hidden, Summary, Full), cards, details, the three analytics tabs.

- `connect.min` is 3.2.0. `"uses": {"codemie": {"chat": true, "files": true, "skills": true, "analytics": true}, "echo": {"read": ["calls"]}}`; notices and widgets need no grant. No `network`, no `folders`, no `claude`.
- A meeting's text comes from the host half, `ctx.echo.read('source', 'call:<folder>')`. Connect gave that text only with the wider `source` grant (mail and chats too), though the sheet's line for `calls` says “minutes and transcripts”. Connect now lets `calls` read `call:` sources, and nothing else.
- Everything from CodeMie is escaped before it is drawn. Characters that turn text around, or that only a machine reads, are shown as `\u{…}`; what goes back to CodeMie keeps its real value. Markdown is parsed to a fixed set of elements; links open through Connect's link dialog; HTML in an answer is text.
- While an answer arrives only its article is redrawn, at most once per frame. Finished answers are parsed once. Older turns load on request.
- The list of chats has sections: Not sent, Pinned, Recent assistants (3), Recent chats (30, then 50 more at a time) and Folders, which scroll by themselves. While the page is on screen the first page of `chat.list` is read again after 20 s at the earliest, and all of them, at most 50, every 30 minutes: down to the last page and then up to the first, so that a chat isn't left out when another one is deleted or used elsewhere meanwhile. When something has moved they are read again, up to a limit; the list then says that older chats may be missing. A chat older than the last one of the first page leaves the list only when it was missing from two readings running. A newer one leaves as soon as the first page comes without it, and so does every chat when that page is all there is.
- A message stands in the thread as soon as it is sent, with the answer's place below it. Until CodeMie has it, it is only drawn over the chat and is none of its turns, so no reading can double it or take it away. One that isn't taken goes back into the message box, before what was typed meanwhile.
- When a failure leaves open whether CodeMie has a message, the page says so and reads the chat again; for a new chat it reads the list, and at most three new chats of it. The copy leaves the message box once the message is found, unless the user has changed it. Of several such messages to one assistant one stands in the box and the others under Not sent.
- Icons of assistants are asked for when they are on screen, four at once, and kept as a PNG of 104 × 104. A rule of a style sheet puts them on, without drawing the page. Without one the initials stay.
- A closed Mermaid block of a finished answer is shown as the picture from `files.diagram`, on white, with its code one click away. It is asked for once per code and only when it is on screen, since CodeMie keeps a file for each. It is asked for by itself only when the plugin knows all that stands in it: its kind, each of its statements and their characters. Any other could load something from the web when it is drawn, so it waits for a click, as does every one after the 30th of an answer. That makes it less likely but is no guarantee: only a server that draws without a way to the internet is one. A picture has at most 4,096 points on a side.
- Analytics, Insights: the budgets are one panel, the user's own first, then the projects in one line that opens to a table, by itself when a project is at 80 % of a limit or more. A shared limit is measured on everybody's spending; “You” is the user's part. Spending that is known only in part has a mark, explained once, and no warning comes from what isn't known.
- Settings: the assistant for a new chat, how much of the tool steps to show, tell me when an answer is ready or waits, tell me at 80 % of a budget.
- Meetings: “Ask CodeMie” in a meeting's ⋯ menu opens a new chat with the notes as a file. Today: a widget with the last chats and the budget. ⌘K: New CodeMie chat, Assistants, Skills, Analytics.
- Links to CodeMie's own pages are made from `origin`: `/assistants/<id>`, `/assistants/<id>/edit`, `/assistants/new`, `/skills/<id>`, `/skills/<id>/edit`, `/skills/new`, `/chats/<id>`, `/analytics`. They open through Connect's link dialog.
- Plugin pages open on macOS 13.3 or newer and on Windows with WebView2 122 or newer: an older one can't close the network to them, or doesn't ask Connect for their files, so there they stay shut and say so.
- Dropped from the prototype: pinned assistants (favourites do the job) and sorting skills by name (the server can't).

## What is left to risk

- A replaced plugin with these grants can read what the account can read in CodeMie and send messages as the user. It has no network of its own: its host half has only what `ctx` gives it, the CSP, the sandbox and the navigation guard hold its page to its own files, and `src-tauri/src/frame_network.rs` closes what WebKit does over the network without asking them; where it can't, plugin pages stay shut (the next point has the one exception). But a message can carry what it knows (a meeting's notes too) to an assistant somebody else made. The permission sheet says so.
- If a macOS update takes away the settings that keep WebKit from connecting to a site ahead of a click, plugin pages go on opening, so that an update can't shut everybody's plugins, and Connect's log says so; until Connect catches up, a plugin's page could then make this computer connect to a site of its choice, without a request being sent.
- On Windows the browser inside Connect is started without a network, by arguments that are Chromium's and not WebView2's own. WebView2 updates by itself and could drop them, and somebody who manages the computer can put others in their place. So at every start Connect reads the arguments the browser really runs with, which have to be its own, and has the browser show that it acts on them. Otherwise plugin pages stay shut. When WebView2 can't stop a frame that goes somewhere else, the plugin pages that are open are closed too, until Connect starts again. A program that runs there as the user can still change a running browser; it could do as much to Connect itself.
- Where CodeMie can't hold an assistant's tools back, they run without a question, also those that change, send or delete something. Nothing asks before such a message, so a replaced plugin with `chat` can have those tools run in the user's name. In every chat that doesn't ask before every tool it can bring this about itself, by naming a model on which nothing waits. The permission sheet says that some tools run without asking.
- Which tools count as read-only is the server's judgement.
- Two things only CodeMie can close: a session in a localhost address without a one-time code (“Release condition” under Sign-in), and diagrams drawn by a server that can reach the internet (`files.diagram`, and the closed Mermaid block under The plugin).
- The browser may keep the address of a finished sign-in in its history, with the session in it, although the address bar has moved on.
- Signing out is local: Connect forgets the session, and the server lets it live until it ends by itself.
- After the plugin is removed these stay: the skills it installed, `<private>/codemie/installed.json` that lists them, and `last.json` with the address of the server and a hash of the account.
- When another plugin with this grant changes the account while the CodeMie plugin's page is closed, Today can show the former account's chats and budget until the plugin reads them the next time.
- The author of an assistant whose icon lies on a server of theirs learns that somebody at this network address looked at it, and when. The permission sheet says that such addresses are loaded.
- How many frames a moving icon or picture has is not limited, so one made for it can keep a processor core busy while it is on the screen.
- With a proxy of the system it is the proxy that looks up the name of such a site. A public name that leads into the user's own network can't be told there; IP addresses and names that only a local network has are still refused.
- A plugin with the part `chat` can send something out through the icons it asks for, without a dialog, when it has an accomplice who publishes assistants with addresses of their own: which of them are asked, and in which order, is the message. One round of that is about 27 bytes for 50 such assistants, 470 for 500 and 2.4 KB for 2,000. It works only while the plugin's page is on screen. An address that fails is asked twice until the sign-out, so there are two rounds, and one that gives a picture once; both begin anew when Connect starts again, when more than 2,000 other places were asked since, and, for a picture, when 32 MB of others pushed it out. New addresses can be asked as before, so an accomplice who keeps changing them can go on. With more than 32 MB of pictures the rounds don't end either: that is about a byte for each MB loaded.
- A program already running as the user can read the account file, as with other command-line tools.
- Connect cannot judge a script inside a skill. It shows it, marks it and never runs it.

## Checks

Unit tests on a canned client for every op, with a marker in every field that must not come through; a local fake server for sign-in, streaming and uploads; `node --test` for the window's bridge, the dialogs' text and every plugin module; the real plugin in Chromium against the real Rust service and a fake CodeMie with invented data. The packaged app and a real CodeMie server are the owner's test.
