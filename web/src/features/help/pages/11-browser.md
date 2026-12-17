# Web pages

Workbench has a browser of its own: a Chrome on the Workbench machine draws each page, and Workbench shows it as a tab beside your sessions. Every site works there, also those that refuse to be shown inside another app (GitHub, GitLab, Google, documentation sites), and so do the dev servers running on the Workbench machine, from your phone too.

## Opening a page

**Ctrl+K** → *Open Web Page…*, or the globe button of an app preview (*Open in Workbench's browser*). Agents open pages themselves: when one does, the page appears as a tab. Type into the address bar to go elsewhere; **Back**, **Forward** and **Reload** are beside it, and the last button opens the page in your own browser.

Click into the page to give it the keyboard (a thin blue line says it has it). Then keys, the mouse and the wheel go to the page. **Ctrl+C** copies what you selected in the page, **Ctrl+V** pastes into it, **Ctrl+L** goes to the address bar, **F5** reloads, **Alt+←** and **Alt+→** go back and forward. A page's alerts and questions appear over it to answer. Closing the tab closes the page.

## Agents and pages

An agent can open a page, read it (as text with its links, buttons and fields numbered), take a picture of it, and use it: click, type, choose, scroll. You see everything it does on the same page, and the toolbar names the agent and its last step ("Claude · clicked e12"). Click into the page to take over at any time. An agent sees only the pages of its own project.

## Sign-ins

Pages are signed in with one of two profiles (**Settings → Browser**, or the banner over a page until you choose):

- **Its own** (the default): sign in to sites in Workbench's browser once, and they stay signed in there.
- **Your Chrome's**: each time the browser starts, it takes a copy of the cookies and site data of a profile of the Chrome on the Workbench machine, so pages open signed in as you are there. Sign-ins made in Workbench's browser are then not kept, and the copy is deleted when the browser stops.

Agents use the same sign-ins: with your Chrome's, an agent can act with your accounts. Ask for what you want done.

## Saved passwords and addresses

The **key button** in the toolbar fills the page with what your Chrome on the Workbench machine saved: a login for the page's site, one of your addresses, or any other saved login (*Other saved logins…* searches them). Click into the field to fill first if the page has several forms. Turn it on once: **Settings → Browser → Fill in from Chrome**, or the key button offers to.

When an agent needs to sign in, it asks: a card over the page names the agent and lists the logins of that site. Choose one and **Fill**, or **Don't fill**. The agent learns which fields were filled, never the password; a filled password stays hidden, also from the page's "show" button. In Settings you can let agents fill without asking, or never.

## On the phone

The **Web** tab shows one page at a time under its address row. The square with a number lists the open pages: tap one to switch to it, **×** to close it, or type an address at the top to open another. Tap to click, drag to scroll, and the keyboard button types into the page, with a row of keys a phone keyboard lacks (Esc, Tab, arrows, ⌫, ⏎) and the key button. When an agent opens a page, or asks to fill one, a message offers to show it.

## Limits

The browser runs only while a page is open and stops a few minutes after the last one closes; a page nobody looked at or used for 30 minutes is closed (its tab opens it again when you look at it). At most 20 pages. Pages cannot reach Workbench itself. Downloads are refused. Not on Windows.

More in the repository's `docs/browser.md`.
