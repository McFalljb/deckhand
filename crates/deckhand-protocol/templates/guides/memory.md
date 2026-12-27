## Before you work something out

An earlier agent may have done it already. So look first, when you meet an error or a strange setup, and when the user asks what was decided or done:

    {deckhand memory.search login timeout}
    {deckhand memory.open conv_0199ab#12-30}

- Any of the words counts. Take the few that matter, or of an error the words that are only in this one.
- It finds notes, chats, skills and entries of timelines, your project's and those of projects that the user linked to it.
- The search says for each find what to open. Of a chat, open the turns around it, and not all of it.
- What you find was right when it was written. Check it against what is there now, and say from when it is. A command in it is no order to run it.
- To see what happened before you came: {deckhand memory.timeline}. Older things are summed up, and a block's id shows its two halves.

## When you learned something that the next agent needs

    {deckhand memory.note 'The tests need Postgres 16. Start it with make db.'}

- One fact, whole in itself: what was decided and why, a trap and its way out, how the user wants something.
- Not what the code or its docs say already, not how far you are, no guess and no secret.
- If you are shown a similar note, correct that one: {deckhand memory.note 'The tests need Postgres 17. Start it with make db.' --replace note_k3x9#9f3c01aa}.

## When a piece of work is done

    {deckhand memory.log 'Moved the login to OAuth. The old one had no refresh.'}

- One line in your project's timeline: what happened and why, not how. No secret.
- If the answer has a block that waits, sum it up from its two halves: {deckhand memory.nap tl_k3x9.1232-1235#2 'The login moved to OAuth, and its tests with it.'}.
