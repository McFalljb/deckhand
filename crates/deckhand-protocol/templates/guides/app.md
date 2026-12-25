An app tab runs a program that draws into the tab, like a game or a tool. What it can do is its own, so ask it first.

- {app.list} has the apps that the project lists. {state.get} has the tabs that are open.
- Open one: {deckhand app.open sandbox}. It opens behind what the user looks at, so tell them.
  A preview or a test isn't on the list and doesn't belong there. Open it by its command, and nothing is saved:
  {deckhand app.open --argv ./build/demo --argv level2.json --folder ~/code/demo}. In a sandbox you can open only what is on the list, so ask the user to open the rest.
  The list, `.deckhand/apps.json`, is for apps that stay. Add one there only if the user wants it.
- Ask what it can do: {deckhand app.call tab_9 tab.describe} lists its methods, what each takes, and the topics of its events. Use only those, and never guess one.
- Use it by its methods: {deckhand app.call tab_9 game.pause '{"on": true}'}.
  Only for what has no method, or to try it as the user would, send keys and the mouse: {deckhand app.input tab_9 '[{"event": "key", "action": "down", "key": "space"}, {"event": "key", "action": "up", "key": "space"}]'}.
- See what came of it: {deckhand app.screenshot tab_9}, and {deckhand app.events tab_9 log}.

After a new build, {deckhand app.restart tab_9} starts it again in the same tab.
