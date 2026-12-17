# Web pages in Workbench

Workbench's browser opens web pages as tabs beside your agent sessions. A headless Chrome (or Chromium, Brave or Edge) on the Workbench machine draws each page and Workbench streams it into the tab, so:

- every site works, also those that refuse to be framed (GitHub, GitLab, Google, MDN, Stack Overflow), which an app preview shows as "refused to connect";
- the Workbench machine's dev servers (`localhost:5173`) work from every device, the phone included;
- agents open, read and use the same pages you see, and you can take over at any moment.

## Using it

- **Open a page:** Ctrl+K → *Open Web Page…*; the globe button of an app preview; or an agent opens one.
- **In the page:** click to give it the keyboard. Keys, the mouse, the wheel, Ctrl+C (copies the page's selection to your clipboard) and Ctrl+V (pastes) go to the page. Ctrl+L focuses the address bar, F5 reloads, Alt+←/→ go back and forward. JavaScript alerts, confirms and prompts are answered in a card over the page.
- **The toolbar:** back, forward, reload or stop, the address, the agent that used the page last and what it did, and "open in your own browser".
- **Closing the tab** closes the page. A page that went away by itself (unused for 30 minutes, a restart) opens again when you look at its tab.
- **Phone:** the **Web** tab. The numbered square lists the pages (switch, close, open a new one); tap to click, drag to scroll, the keyboard button to type, with a row of Esc, Tab, arrows, Backspace and Enter.

## Agents

| tool | what |
|---|---|
| `browser_open {url, background?}` | opens a page in the session's project and shows it to you (unless `background`); answers the page's id once it loaded |
| `browser_tabs` | the project's pages: URL, title, loading, who opened it, whether you are looking at it, an open dialog |
| `browser_navigate {tab, url? \| action}` | another URL, or back, forward, reload, stop |
| `browser_read {tab, mode?, selector?, offset?, maxChars?}` | the page as text with its controls numbered: `[e12 button "Sign in"]`, `[e13 link "Docs" → /docs]`, `[e14 textbox "Search" = "rust"]` (passwords masked); long pages in parts; `mode: "text"` without numbers |
| `browser_screenshot {tab, fullPage?}` | a PNG, one pixel per CSS pixel |
| `browser_act {tab, action, …}` | `click`, `doubleClick`, `rightClick`, `hover` (an element number, or x/y from a screenshot), `type` (`submit` presses Enter), `press` (`Control+A`), `select`, `scroll`, `dialog`, `wait` (for text, or the load) |
| `browser_fill {tab, what, username?, address?}` | fills the page with a login (`what: "login"`) or address (`"address"`) saved in your Chrome; asks you first by default; the agent is told which fields were filled, never the password |
| `browser_close {tab}` | closes the page |

A session sees only its own project's pages. `workbench_open_url` also opens a site that refuses frames in the browser instead of an empty app preview. `browser_act` is marked as changing things: with your Chrome's sign-ins, a click acts with your accounts.

## Sign-ins

`[browser]` in config.toml, or Settings → Browser:

```toml
[browser]
signins = "chrome"          # "own" (default): the browser's own profile; "chrome": a copy of your Chrome's
chrome_profile = "Default"  # which Chrome profile; default: the one Chrome used last
# enabled = false           # no browser: app previews only, and agents have none
# program = "/usr/bin/chromium"
```

With `chrome`, the browser copies the profile's cookies, local and IndexedDB storage and preferences into Workbench's data folder each time it starts (Chrome refuses to be driven on its own profile folder), and deletes the copy when it stops. Nothing is written back to your Chrome. On Linux Chrome decrypts the copied cookies with your desktop's key store; Settings says so when it could not.

## Saved logins and addresses

The key button in the toolbar (and in the phone's key row) fills the page with what your Chrome saved: the logins of the page's site, your addresses, or, after a search, any other saved login. An agent asks with `browser_fill`; a card over the page names the agent and lets you choose the login or address, or refuse. Off by default:

```toml
[browser]
autofill = true             # fill pages with the logins and addresses of chrome_profile
agent_autofill = "ask"      # agents: "ask" you each time (default), "always", "never"
```

Workbench reads Chrome's `Login Data` and `Web Data` of the profile each time something is filled (read-only; Chrome may stay open) and decrypts one password at a time, with the key Chrome keeps in the desktop keyring (Secret Service: GNOME Keyring, KeePassXC…). It never unlocks the keyring: when it is locked, unlock it on the desktop. Settings → Browser says how many logins and addresses it found and whether passwords can be read.

A login fills the page only on its own site (same host, port and scheme; a login saved for http also fills https). The values go into the page's fields from inside Chrome, checked against the page's origin in the same step, and the page's own scripts see them as if typed; the site gets the password when the form is sent, as from Chrome itself.

## Security

- Chrome is driven over a pipe, never a debugging port: no other program on the machine can drive the browser that holds your sign-ins.
- Pages cannot reach Workbench: its address is refused, and requests to it from a page are blocked inside the browser.
- Only http(s) pages open. Downloads are refused.
- Only your signed-in devices use the page routes; agents use the tools, confined to their project.
- A filled password never leaves the server and Chrome: not to the web client, not to agents, not to the logs. In the page, a filled password field stays masked (also when the site's "show password" turns it to text), cannot be copied, cut or dragged, and `browser_read` and the copy key give `••••` for it. What an agent can still do: send the form, which signs it in.
- Agents fill only after you allow it, by default, and only into the page you saw. "Don't fill" tells the agent not to ask again.

See "Browser" in `docs/ARCHITECTURE.md` for the design.

## Limits

Filling: Linux, with Chrome's keys in Secret Service (not KWallet, not `password_store = "basic"`), fields in the page itself (not inside frames), no payment cards. At most 20 pages. The browser starts with the first page and stops 5 minutes after the last one closes; a page nobody looked at or used for 30 minutes is closed. No downloads, no file uploads, no browser extensions, no pinch zoom on the phone. Linux and macOS (macOS untested); not Windows.
