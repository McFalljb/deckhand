//! The world, and what the engine answers. No clock, socket or screen: `engine` has those.
//!
//! In logical px: a wall at 20,120, a coin at 300,200, and a square that moves 2 px each tick along y = 40, or stays where
//! `game.set` put it. Tests of the window go by these places, colours and texts.

use deckhand_protocol::bridge::Message;
use serde_json::Value;

/// One of the things it draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Thing {
    pub id: &'static str,
    pub label: &'static str,
    /// In logical px.
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
    pub rgb: u32,
}

const WALL: Thing = Thing { id: "e:2:1", label: "wall", x: 20, y: 120, w: 200, h: 20, rgb: 0x40A040 };
const COIN: Thing = Thing { id: "e:3:1", label: "coin", x: 300, y: 200, w: 16, h: 16, rgb: 0xF0D020 };
const SQUARE: Thing = Thing { id: "e:1:1", label: "square", x: 20, y: 40, w: 40, h: 40, rgb: 0xFF4040 };

pub struct Game {
    pub tick: u64,
    /// The square: where it was drawn last, or where it was put.
    at: (i64, i64),
    moving: bool,
    pub visible: bool,
    /// The screen that the tab is on: how often it shows a picture, and how finely.
    pub fps: u32,
    pub scale: f64,
}

/// What a line leads to: first something for the output, then an answer.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Heard {
    pub say: Option<String>,
    pub answer: Option<String>,
    /// After the answer it ends.
    pub quit: bool,
}

impl Game {
    pub fn new(fps: u32, scale: f64) -> Self {
        Self { tick: 0, at: (0, 0), moving: true, visible: true, fps, scale }
    }

    /// The world as it is drawn on a surface so wide, in logical px. What is on top comes last.
    pub fn picture(&mut self, width: i64) -> [Thing; 3] {
        if self.moving {
            self.at = (SQUARE.x + (self.tick * 2) as i64 % (width - 60).max(1), SQUARE.y);
        }
        [WALL, COIN, Thing { x: self.at.0, y: self.at.1, ..SQUARE }]
    }

    /// `pace`: how many pictures it makes in a second now.
    pub fn hear(&mut self, line: &[u8], pace: u32) -> Heard {
        let request = match Message::read(line) {
            Ok(request) => request,
            // (nobody can tell what it is the answer to)
            Err(why) => return Heard { say: Some(format!("fake-app: a line that isn't of the protocol: {why}")), ..Heard::default() },
        };
        if request.kind == "input" {
            return Heard { say: Some(format!("input: {}", String::from_utf8_lossy(line))), ..Heard::default() };
        }
        let (say, result) = self.asked(&request, pace);
        let answer = |id: &String| format!(r#"{{"id":{},"v":1,"type":"result","result":{result}}}"#, Value::from(&**id));
        Heard { say, answer: request.id.as_ref().map(answer), quit: request.kind == "tab.quit" }
    }

    /// What it says to a request, and the `result` it answers with.
    fn asked(&mut self, request: &Message, pace: u32) -> (Option<String>, String) {
        let ok = |data: &str| format!(r#"{{"ok":true,"data":{data}}}"#);
        let path = request.field::<String>("path").unwrap_or_default();
        let number = |name: &str| request.field::<f64>(name);
        let no_path = |at: &str| format!(r#"{{"ok":false,"error":"no such path","code":"no_path","path":{}{at}}}"#, Value::from(&*path));
        let say = match &*request.kind {
            "tab.ping" | "tab.quit" => None,
            "tab.visible" => {
                self.visible = request.field("visible") == Some(true);
                Some(format!("visible: {}", self.visible))
            }
            "tab.display" => {
                self.fps = number("fps").map(|fps| fps as u32).filter(|fps| *fps > 0).unwrap_or(self.fps);
                self.scale = number("scale").filter(|scale| *scale > 0.0).unwrap_or(self.scale);
                Some(format!("display: fps {}, scale {:.2}", self.fps, self.scale))
            }
            "tab.describe" => return (None, ok(DESCRIBED)),
            "game.get" => {
                let value = match &*path {
                    "square" => self.square(),
                    "tick" => self.tick.to_string(),
                    "display" => format!(r#"{{"fps":{},"scale":{:.2},"pace":{pace}}}"#, self.fps, self.scale),
                    _ => return (None, no_path(r#","at":"game""#)),
                };
                return (None, ok(&format!(r#"{{"value":{value}}}"#)));
            }
            "game.set" if path != "square" => return (None, no_path("")),
            "game.set" => {
                let value: Value = request.field("value").unwrap_or_default();
                self.moving = !value.is_object();
                if !self.moving {
                    let place = |field: &str| value[field].as_f64().unwrap_or_default() as i64;
                    self.at = (place("x"), place("y"));
                }
                let square = self.square();
                return (Some(format!("game.set square: {square}")), ok(&format!(r#"{{"value":{square}}}"#)));
            }
            // an answer, never silence
            other => return (None, format!(r#"{{"ok":false,"error":"not supported by the fake app","code":"not_supported","method":{}}}"#, Value::from(other))),
        };
        (say, ok("{}"))
    }

    fn square(&self) -> String {
        let ((x, y), Thing { w, h, .. }) = (self.at, SQUARE);
        format!(r#"{{"x":{x},"y":{y},"w":{w},"h":{h},"moving":{}}}"#, self.moving)
    }
}

const DESCRIBED: &str =
    r#"{"name":"fake","methods":[{"name":"game.get","params":{"path":"square|tick"}},{"name":"game.set","params":{"path":"square","value":"{x, y} or null"}}],"events":["tab.log","tab.boxes"]}"#;

/// `tab.boxes`: where everything is.
pub fn boxes(picture: &[Thing]) -> String {
    let one = |Thing { id, label, x, y, w, h, .. }: &Thing| format!(r#"{{"id":"{id}","label":"{label}","rect":{{"x":{x},"y":{y},"w":{w},"h":{h}}}}}"#);
    format!(r#"{{"v":1,"type":"event","event":"tab.boxes","boxes":[{}]}}"#, picture.iter().map(one).collect::<Vec<_>>().join(","))
}

/// `tab.log`, once a second.
pub fn log(tick: u64, frames: u64) -> String {
    format!(r#"{{"v":1,"type":"event","event":"tab.log","level":"info","text":"tick {tick}, {frames} frames","tick":{tick}}}"#)
}
