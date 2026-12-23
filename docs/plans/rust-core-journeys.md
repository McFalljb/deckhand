# Journeys: how we know the new Deckhand works

Each journey is something you do with Deckhand from start to finish. Together they cover the whole user guide, with the changes the plan makes. Every wave ends by running the ones that can work by then. Before the release, all of them run with real agents on your Mac, a Linux machine and a phone.

- **From wave** is the first wave whose end can run the journey. Until wave 6, stand-ins play the agents.
- **New** marks what today's Deckhand doesn't do, or does differently.
- A journey fails if a step fails, and also if a button does nothing, a screen says "not available yet", or something you can do today is gone.

What must exist is in `rust-core-parity.toml`. This only checks that it works together, from start to finish.

---

## Getting started

### 1. First start on a new Mac
*From wave 5. Needs a Mac account that never had Deckhand.*
1. Open Deckhand. Choose a main folder and look at the list of agents.
2. Install one agent from that list and answer what its installer asks.
3. Finish, add your project folder on the same sheet and start a session in it.

**You should see:** each agent marked as installed or not, the installer running in front of you, and the agent ready to type to. Skipping the setup works too: it doesn't come back by itself, and you can open it again from the settings.

### 2. The switch from today's Deckhand
*From wave 5 on a copy of real data, in wave 6 for real. Needs your Mac.* **New**
1. Update Deckhand while two agents, a shell, a job and a service are running.
2. Read the one screen that lists what will stop. Go back once, then do it again and continue.
3. Open a project and look at your sessions, settings, notes, jobs and Dry Docks.
4. In the settings, go back to the previous Deckhand. Then switch again.

**You should see:** nothing stops before you say so. Afterwards, every project, open session, tab, split and setting is there, and conversations go on where they were. Unsaved text is offered back. Shells open again in their folder. You pair phones and machines again and approve each plugin and service once. That is what the plan suggests; whether to bring them over instead is still yours to decide (D5). Going back gives you the old Deckhand with its sessions and settings as they were at the switch; your notes, skills and job texts keep what you did since.

## Working in a project

### 3. A day's work with three agents
*From wave 5. Needs a Mac.*
1. Open a project. Start Pi, Claude Code and Codex in it, side by side.
2. Give each a task. One asks you something: jump to it and answer.
3. Peek at another without leaving the one you are in.
4. Have one leave you a question without stopping for it. Answer it later, from the sidebar.
5. Start an Antigravity and a Copilot tab too. Open one agent as a chat instead of a terminal (**new**).
6. Look at the changes in the IDE. Stage a file and one part of another, throw one part away, then commit.
7. Write to another agent without opening its tab. Go back to the tab you used last, then to the one before.

**You should see:** each session marked as working, needing you or finished, and the mark is always true. An agent never shows as idle while something it waits for still runs (**new**). The agent with the open question works on, and gets your answer when you give it. All five agents can be started, answered and resumed. Which of them have a chat beside their terminal is still open (D16). The commit holds only what you staged. Your message arrives once, also when that agent was busy, and Deckhand says so when it has to wait.

### 4. Shells and splits
*From wave 3. Needs a Mac.*
1. Open two shells, split the view and drag a tab to the other side.
2. Resize, zoom one pane and come back. Copy text, search in it, and click a link and a file name.
3. Close Deckhand's window while a command runs. Open it again.

**You should see:** the command still running, with its output complete and the splits where you left them. There is no fixed number of panes any more (**new**).

### 5. Files and editing
*From wave 3; the look at old versions from wave 5. Needs a Mac.*
1. Find a file by its name, go to one of its symbols, then back to where you were. Edit with several cursors, find and replace in the file, fold a part, undo, save.
2. Search the whole project for a word. Replace it everywhere except in one place, look at the preview first, then undo it.
3. Turn on autosave in the settings and leave a file you changed.
4. Have another program change the same file while you have unsaved text.
5. In the Explorer, make, rename, move and copy several files with the keyboard and by dragging, also to and from Finder. Delete one and bring it back with undo.
6. Open a Markdown file with pictures, and an image. Compare a file with its last commit.
7. Force Deckhand to quit with unsaved text, then open it.

**You should see:** Deckhand asks which version to keep and never overwrites either one silently. The unsaved text is offered back. The replace leaves out exactly the place you chose, names every file it couldn't change, and its undo gives back the same files. Autosave never writes over a file that changed on disk. Pictures show in the Markdown.

### 6. Branches, history and Dry Docks
*From wave 5. Needs a Mac and a project with a remote you can push to.*
1. Make a branch, commit on it and publish it. Fetch and pull what somebody else pushed. Delete the branch once it is merged.
2. Switch branches while you have changes that the switch would write over, and while an agent works in that folder.
3. Look through the history, open one file of an old commit, and see who wrote the line you are on.
4. Show another checkout of the project and start a session in it. Remove it once it is merged.
5. Build a Dry Dock from two projects, start a session in it, and save it as a template.

**You should see:** nothing reaches the network until you press for it, and a push never forces. Deckhand names the files that are in the way and changes nothing. The agent works in the folder you chose, and Deckhand refuses to remove a checkout that still has work in it.

### 7. A web page and an app beside the agent
*From wave 5. Needs a Mac.*
1. Ask an agent to open your project's page, click through it and take a picture. Take over halfway, then hand it back.
2. Point at a button and at a line of code, write a comment on each, and send your next message.
3. Open an app from the project's list. Ask the agent to open a one-off preview, too.

**You should see:** the agent's tab open behind yours, never in front. Your comments arrive with your message. Passwords on a page are never shown to the agent. The preview needs no entry in the project's list, and an app listed in a parent folder is found as well (**new**).

### 8. Find an old conversation
*From wave 5. Needs a Mac with some weeks of history.*
1. Search for words from an old conversation, open it and go on with it.
2. Rename a session, pin one, hide one. Start a chat outside any project.
3. In the list of projects, sort it, show only the pinned ones, remove one and find it again. Forget the ones whose folders are gone.

**You should see:** the right conversation, resumed with the same agent and account. Each project has its own row, with only the sessions you started in that folder. Removing or forgetting one deletes no file. Right after the switch, the search says that it is still building its index (**new**).

## Agents

### 9. Agents that work together
*From wave 5. Needs a Mac.*
1. Ask one agent to give work to two helpers and wait for them.
2. Open a helper's details. Stop one of them.
3. Have two agents in different tabs ask each other something. Mute one.

**You should see:** each helper with its task, model, progress and result. The first agent goes on by itself when they finish, and hears about each only once (**new**). A muted agent isn't disturbed.

### 10. Accounts, limits and usage
*From wave 5. Needs two accounts of one agent.*
1. Add a second account, make it the default for one project and start a session there. Set launch options for that agent, for every project and for this one.
2. Look at the usage page.
3. Let an account reach its limit, once with a fallback model set and once without.

**You should see:** each account's limits and when they reset. With a fallback, the session goes on with it. Without one, it waits and goes on by itself after the reset (**new**).

### 11. What agents may do
*From wave 5. Needs a Mac.*
1. Set how strict Deckhand is. Then allow one thing for one project only (**new**).
2. Let an agent try something that isn't allowed, and something that has to ask you.
3. Give one agent lasting permission to edit one skill. Undo its edits and take the permission back.
4. Write down a standing permission for a project, such as "merge without asking". Start a new session there (**new**).
5. Give a read-only helper a task. Then ask it to change a file, push a branch and open one of the project's apps.

**You should see:** the read-only helper reads everything and tries things out in its own scratch folder, but can do none of those three, and says so. A refusal tells the agent what it can do instead (**new**). The question shows what will happen and who asks. The new session knows the standing permission. No agent can change any of this itself.

### 12. Skills, helpers and shared instructions
*From wave 5. Needs a Mac with at least two agents installed.*
1. Write a skill, choose where it applies and use it in two different agents.
2. Copy a skill you already had into Deckhand. Archive it and bring it back.
3. Change a helper's instructions. Edit the instructions that all agents read. Turn off one tool for one project.
4. Save that project's choice of tools as a template and use it for another project. Change the template.

**You should see:** both agents using the skill. The second project follows the template, and you can take it off again. When a file of a skill changes, Deckhand asks you before trusting it again. Your originals can always be restored.

### 13. Settings and extensions that change under a running agent
*From wave 5. Needs a Mac.*
1. Change an agent's settings while one of its tabs is working and another is idle.
2. Update that agent.

**You should see:** a bar that says which tabs are out of date. Idle ones reload when you click, and busy ones when they finish. Conversations stay.

## Atlas, memory and jobs

### 14. Atlas and what it remembers
*From wave 5. Needs a Mac.*
1. Ask Atlas what is going on, and to start a session for you.
2. Tell it a fact to remember. Ask an agent in another session about it.
3. Edit that memory, lock it, then make Deckhand forget another one. Review what waits for you in Atlas's inbox and undo one change.

**You should see:** the fact turning up where it belongs and not in unrelated projects. What you forget doesn't come back.

### 15. A job from start to finish
*From wave 5. Needs a Mac.*
1. Make a job with a schedule, a script step and a prompt. Run it now.
2. Watch it live, stop it, change its text and run it again, all on one page (**new**).
3. Open its result. Answer what it needs from you. Let it hand its findings to a new session.
4. Ask Atlas to make a job that runs a script.
5. Pause all jobs, then resume.

**You should see:** *stopped* isn't shown as *failed*, and a run that did nothing says why. Atlas has to ask before it saves a job with a script, unless you chose the freest setting (**new**). Spending and time limits hold.

### 16. A service that keeps running
*From wave 5. Needs a Mac; the last step needs a restart of it.*
1. Add a development server as a service. Open its page and read its log.
2. Kill it from outside. Then edit its file outside Deckhand.
3. Close the window, then update Deckhand.
4. Restart the Mac.

**You should see:** it starts again after the kill, and the changed file waits for your yes while the old one keeps running. It keeps running through the window closing and the update. After the restart it comes back when you log in, if you chose that (**new**).

## Away from the Mac

### 17. Another machine
*From wave 5. Needs a Linux machine or a second Mac that both reach directly, for example over Tailscale.* **New**
1. Pair it. Deckhand installs itself there over SSH, once.
2. Open a project there, run an agent and a shell, edit a file and open a web page it serves.
3. Move your Mac to another network, then let it sleep for ten minutes.
4. Move a conversation from your Mac to it. Start and stop one of its services.
5. Remove the machine.

**You should see:** everything as if it ran on your Mac, marked with the machine's name. After the network change or the sleep it catches up by itself, and nothing is typed or run twice. If there is no direct way to the machine, pairing says so and what to do about it.

### 18. A browser and a phone
*The browser from wave 3 with projects, files and shells; the rest from wave 5. Needs a phone, once an iPhone and once Android.*
1. Turn on web access and pair both with a code.
2. Use the window, the browser and the phone at once, each on a different session (**new**).
3. On the phone: answer an agent, scroll and copy from the terminal, type with its keyboard, edit a file, look at a picture in a Markdown file and run a job.
4. Lock the phone for a while, then open it again.
5. Set up HTTPS and get a notification with the page closed. Then revoke the phone.

**You should see:** nobody's screen moves anyone else's. If the phone can't connect, it says why and offers to try again, never a black screen. After you revoke it, it has to pair again.

### 19. Notifications
*From wave 5. Needs a Mac.*
1. Choose what may notify you, and how, for each kind.
2. Let sessions finish, fail and ask you something, with the window in front, in the background and closed.

**You should see:** each one once, in the way you chose, and a click opens the right place. The number on the Dock icon is right.

## Making it yours, and when things go wrong

### 20. Look, keys and commands
*From wave 5. Needs a Mac.*
1. Change the theme, the text sizes and light or dark, and how the editor wraps, indents and saves. Fold the columns, and make the window small.
2. Do a day's usual things from the command palette and with shortcuts only.
3. Point at a part of Deckhand's own window and leave a comment on it for an agent.
4. Go through every settings page, find a few settings by searching, and use each control once.
5. Change the window itself through its files: another key for an action, a colour in a theme, and a small panel of your own. Then make a mistake in one of them.

**You should see:** changes at once and still there after a restart, those in the files too. After the mistake the window keeps what it had and says what is wrong. Every shortcut in the guide does what the guide says.

### 21. Plugins
*From wave 5. Needs a Mac and a paired Linux machine.* **New**
1. Install a plugin that has its own panel. Read what it asks for and approve it.
2. Use its panel. Quit and reopen Deckhand: its data is still there.
3. Change one of its files, then go back to the previous version.
4. Install one that keeps failing. Pause all plugins.
5. Install one that adds an install rule for an agent. Approve the rule in the settings, then remove it.
6. Install one on the Linux machine. Look at it from your Mac, review its panel there and use it.

**You should see:** nothing of a plugin runs before you approve it, or after it changed. The failing one is switched off, and Deckhand tells you. Pausing stops all of them at once. The rule changes nothing until you approve it. The Linux machine's plugin is a plain card until you approve its panel, and then acts only on that machine.

### 22. Restart in the middle of everything
*From wave 3 with shells and files; from wave 5 with everything. Needs a Mac, and Linux once.*
1. Have agents working, a question waiting, a job, a service, helpers, unsaved text, a browser tab and a split screen.
2. Kill Deckhand's background program. Then quit and open the window. Then use *Stop All Sessions*.
3. Restart the machine.

**You should see:** after the first two, everything still running, the question still waiting, and nothing done twice. If Deckhand can't tell whether something was done, it says so (**new**). After the last two, everything comes back in its place and the agents resume.

### 23. Updating Deckhand itself
*From wave 5 with test builds, in wave 6 with real ones. Needs a Mac and a Linux machine.*
1. Take an update while agents work.
2. Update the paired machine with one click.
3. Offer it a damaged update.

**You should see:** agents working on through the update. The damaged one is refused and changes nothing.

### 24. Scripts and the command line
*From wave 5. Needs a Mac and a Linux machine without a screen.*
1. In a shell in Deckhand, ask for the state, open a page and wait for an agent. Use the built-in help to find each command.
2. Run a script that needs data as JSON.
3. On Linux, turn on web access and pair a browser from the terminal alone.

**You should see:** short, readable answers, and JSON when you ask for it (**new**). An error says what to try next (**new**). An old command name is answered with "unknown", and the docs list the new one.

### 25. Your data, and finding out what is wrong
*From wave 5. Needs a Mac.*
1. Find where everything is kept, using the guide. Move your notes to another folder.
2. Damage Deckhand's saved file on purpose, then start it.
3. Look at the logs, and check that no password or token is in them.

**You should see:** Deckhand starts, says what it couldn't read and keeps the damaged file. Nothing leaves your Mac except what the guide names.

---

## Which chapter is covered where

| Chapter of the guide | Journeys |
|---|---|
| Start your first session | 1, 3 |
| The window | 1, 3, 9, 13, 20 |
| How Deckhand runs | 4, 22 |
| Services | 16 |
| Projects, sessions and chats | 3, 6, 8, 10, 12, 17 |
| Tabs | 3, 4, 7, 10 |
| The terminal | 4, 18 |
| Editor tabs · Markdown tabs · The Files tab | 5, 6 |
| The Changes tab | 3, 6 |
| The Settings page | 10, 11, 12, 20, 21 |
| Hot reload | 13 |
| Atlas | 14 |
| Jobs | 15 |
| Notifications | 19 |
| The palette and quick settings · All shortcuts · All palette actions | 20 |
| Deckhand in a browser | 18, 24 |
| Updates | 2, 23 |
| Your data | 2, 25 |
| Troubleshooting | 22, 25 |
| Mods and capabilities (now plugins) | 20, 21 |
| Peer messaging | 9 |
| Contents · Coming soon | Nothing to do there |
