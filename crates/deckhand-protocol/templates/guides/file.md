## Show the user a file

    {deckhand file.show docs/plan.md --anchor setup}
    {deckhand file.show src/main.rs --line 120}

- Markdown shows as a page, which follows the file when it changes. Any other text shows in an editor, and a picture as itself.
- Never make HTML of a file, start a web server or open a `file:` address to show it.
- The tab is behind what the user looks at, so tell them that it is there. Nothing of the file comes back to you, and one that is open already isn't opened twice.
- {file.open} puts the file in front of them instead. Use it only if they asked for that.

Read, search and change files for your own work with your own tools.
