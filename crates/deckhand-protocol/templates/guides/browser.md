## In this order

1. Find the page: {browser.tabs}. Or open it: {deckhand browser.open localhost:3000}. It opens behind what the user looks at, so tell them.
2. Wait until it is there: {deckhand browser.wait tab_7 --loaded}. Do that after each step that leads to another page, too.
   What a page fills in later, like the results of a search, isn't there yet when it has loaded. Wait for that itself: {deckhand browser.wait tab_7 --text 'blue shoes'}, or {deckhand browser.wait tab_7 --selector .results}.
3. Read it: {deckhand browser.read tab_7 --mode outline} gives everything that you can act on a reference, like `ref=e12`.
4. Act on a reference: {deckhand browser.click tab_7 ref=e12}, or {deckhand browser.type tab_7 'blue shoes' --selector ref=e4 --submit}.
5. The answer says what you hit, and whether the page changed or still loads. If it changed, begin again at 2: the old references are gone.

If an action was interrupted or took too long, it may have been done all the same. Read the page before you do it again.

To see how it looks: {deckhand browser.screenshot tab_7}.

## What is the user's

- What you send with {browser.upload} waits for their yes, and so does a download. Tell them what it is and that they are asked.
- They see what you do in the page. If they stop you or take over the tab, leave it alone and ask them. Don't go on in another tab.
- Passwords, card numbers and one-time codes are theirs to type, and so is everything in a frame inside the page. Ask them to press *Take over* on the page, and *Hand back* when they are done.
  You aren't told when they have. To know it, ask, and wait for the answer: {deckhand ask_user 'Are you signed in, and is the page handed back?' --options Yes}.
- If an answer says that the page changed the clipboard, your action did work. Tell the user, and don't rely on what is in the clipboard.

## What never works

- Running JavaScript in a page. What is in it you get with {browser.read}.
- Addresses with `file:`, and the browser's own pages. To show the user a file: {deckhand file.show docs/plan.md}.

## When something is wrong with the page

Nothing is recorded before you ask for the first time. So ask once, bring the problem about, and ask for what came since, by the `next` of the first answer:

    {deckhand browser.console tab_7}
    {deckhand browser.network tab_7}
    {deckhand browser.reload tab_7}
    {deckhand browser.console tab_7 --after 4}
    {deckhand browser.network tab_7 --after 31}
