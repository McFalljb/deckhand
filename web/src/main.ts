// Deckhand in the browser: the core's own view and state streams over one WebSocket (link.ts),
// drawn by one Preact tree (app/App.tsx).

import "@xterm/xterm/css/xterm.css";
import "./app.css";

import { start } from "./app/App.tsx";

start(document.getElementById("app")!);
