//! The Explorer's undo (`panels/ide/ops.js`) on a real folder, with the stamps of the real one.

use super::*;

const MAIN: &str = r#"
import { Ops } from "../ide/ops.js";
import { View, div } from "gpui-kit";
import { look, setUi, watch } from "deckhand";
// (this module isn't on the core's commands yet: what it sends comes out by another door)
const command = async (asked) => (await look({ type: "files", asked }).next());
export default class extends View {
  init() {
    const ops = new Ops(command, () => {});
    let last = "";
    watch(({ ui: { order = "" } }) => {
      if (order === last) return;
      last = order;
      Promise.resolve().then(async () => {
        const { does, given } = JSON.parse(order);
        await ops[does](...given);
        const { undo, redo } = ops.of(given[0]);
        setUi({ done: [undo.length, redo.length] });
      });
    });
  }
  render() { return div(); }
}"#;

/// A folder and a Trash, and what the core's commands do in them: nothing is put where something is.
struct Disk {
    all: TempDir,
    trashed: usize,
}

impl Disk {
    fn root(&self) -> String {
        self.all.path().join("root").to_str().unwrap().into()
    }

    /// Every path in the folder, a file with its text.
    fn shot(&self) -> Vec<(String, String)> {
        fn into(folder: &Path, all: &mut Vec<(String, String)>) {
            for entry in fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                let text = if path.is_dir() { "/".into() } else { fs::read_to_string(&path).unwrap() };
                all.push((path.to_str().unwrap().into(), text));
                if path.is_dir() {
                    into(&path, all);
                }
            }
        }
        let mut all = Vec::new();
        into(Path::new(&self.root()), &mut all);
        all.sort();
        all
    }

    fn answer(&mut self, asked: &Value) -> Value {
        let path = |name: &str| std::path::PathBuf::from(asked[name].as_str().unwrap_or_default());
        let free = |at: &Path| !at.exists();
        fn copy(from: &Path, to: &Path) {
            if !from.is_dir() {
                fs::copy(from, to).unwrap();
                return;
            }
            fs::create_dir(to).unwrap();
            for entry in fs::read_dir(from).unwrap() {
                let entry = entry.unwrap();
                copy(&entry.path(), &to.join(entry.file_name()));
            }
        }
        let bin = self.all.path().join("trash");
        let data = match asked["type"].as_str().unwrap() {
            "create_file" if free(&path("path")) => fs::write(path("path"), "").map(|()| json!({ "path": asked["path"] })).unwrap(),
            "create_dir" if free(&path("path")) => fs::create_dir(path("path")).map(|()| json!({ "path": asked["path"] })).unwrap(),
            "rename_path" if free(&path("to")) => fs::rename(path("from"), path("to")).map(|()| json!({})).unwrap(),
            "fs_copy" => {
                let mut to = asked["to"].as_str().unwrap().to_string();
                while asked["unique"] == true && !free(Path::new(&to)) {
                    to += " copy";
                }
                if !free(Path::new(&to)) {
                    return json!({ "ok": false, "error": "it exists" });
                }
                copy(&path("from"), Path::new(&to));
                json!({ "path": to })
            }
            "delete_path" => {
                let paths = asked["paths"].as_array().cloned().unwrap_or_else(|| vec![asked["path"].clone()]);
                let restore = paths.iter().map(|path| {
                    self.trashed += 1;
                    fs::rename(path.as_str().unwrap(), bin.join(self.trashed.to_string())).unwrap();
                    fs::write(bin.join(format!("{}.from", self.trashed)), path.as_str().unwrap()).unwrap();
                    json!({ "path": path, "id": self.trashed.to_string() })
                });
                json!({ "restore": restore.collect::<Vec<_>>() })
            }
            "restore_path" => {
                let from = bin.join(asked["id"].as_str().unwrap());
                let to = fs::read_to_string(from.with_extension("from")).unwrap();
                assert!(free(Path::new(&to)), "{to}");
                fs::rename(from, to).map(|()| json!({})).unwrap()
            }
            _ => return json!({ "ok": false, "error": "it cannot" }),
        };
        json!({ "ok": true, "data": data })
    }
}

/// Has the panel do one thing, and answers what it asks for until it is done: how much there is to undo and to do again.
fn order(rig: &mut Rig, disk: &mut Disk, turn: &mut usize, does: &str, given: Value) -> (usize, usize) {
    *turn += 1;
    let order = json!({ "turn": *turn, "does": does, "given": given }).to_string();
    rig.update(|shell, _, cx| shell.set_ui(serde_json::from_value(json!({ "order": order })).unwrap(), cx));
    loop {
        let asked = rig.host.looks.take();
        if asked.is_empty() {
            break;
        }
        for (request, found) in asked {
            let answer = disk.answer(&request["asked"]).to_string();
            found.try_send(answer).unwrap();
            drop(found);
            rig.settle();
        }
    }
    let done = rig.update(|shell, _, _| shell.state())["ui"]["done"].take();
    serde_json::from_value(done).unwrap()
}

#[test]
fn undoing_all_that_was_done_in_a_folder_is_how_it_was_and_again_how_it_became() {
    // (without their `panel.json` the others are no panels here)
    let folders = fs::read_dir(format!("{DEFAULTS}/panels")).unwrap().flat_map(|folder| fs::read_dir(folder.unwrap().path()).into_iter().flatten());
    let scripts = folders.map(|file| file.unwrap().path()).filter(|path| path.extension().is_some_and(|ext| ext == "js") && !path.ends_with("main.js"));
    let shipped: Vec<_> = scripts.map(|path| (path.strip_prefix(DEFAULTS).unwrap().to_str().unwrap().to_string(), fs::read_to_string(&path).unwrap())).collect();
    let mut rig = Rig::new(&[&shipped[..], &in_slot("own", "work", MAIN)].concat(), &[]);
    let (mut seed, mut turn, mut kinds) = (7u64, 0, std::collections::BTreeSet::new());
    let mut pick = |n: usize| {
        seed = seed * 48271 % 2147483647;
        seed as usize % n
    };
    for round in 0..12 {
        let mut disk = Disk { all: TempDir::new().unwrap(), trashed: 0 };
        let root = disk.root();
        fs::create_dir_all(format!("{root}/src/deep")).unwrap();
        fs::create_dir(disk.all.path().join("trash")).unwrap();
        for name in ["a", "src/b", "src/deep/c"] {
            fs::write(format!("{root}/{name}"), name).unwrap();
        }
        let (mut shots, mut did) = (vec![disk.shot()], vec![]);
        for step in 0..8 {
            let all = disk.shot();
            let Some((one, _)) = (!all.is_empty()).then(|| all[pick(all.len())].clone()) else { break };
            let folders: Vec<&String> = [&root].into_iter().chain(all.iter().filter(|(path, text)| text == "/" && !path.starts_with(&one)).map(|(path, _)| path)).collect();
            let into = folders[pick(folders.len())];
            let (kind, does, given) = match pick(5) {
                0 => ("file", "create", json!([root, format!("{into}/n{step}"), false])),
                1 => ("folder", "create", json!([root, format!("{into}/n{step}"), true])),
                2 => ("move", "move", json!([root, [{ "from": one, "to": format!("{into}/m{step}") }]])),
                3 => ("copy", "copy", json!([root, [{ "from": one, "to": format!("{into}/k{step}") }, { "from": one, "to": one, "unique": true }]])),
                _ => ("trash", "trash", json!([root, [one]])),
            };
            if order(&mut rig, &mut disk, &mut turn, does, given).0 == shots.len() {
                shots.push(disk.shot());
                kinds.insert(kind);
                did.push(kind);
            }
        }
        if cfg!(not(unix)) {
            // (no file is told from another there: what is in the Trash comes back, and nothing else is touched)
            for _ in &did {
                order(&mut rig, &mut disk, &mut turn, "back", json!([root, "undo"]));
            }
            let left = did.iter().rposition(|kind| *kind != "trash").map_or(0, |last| last + 1);
            assert_eq!(disk.shot(), shots[left], "round {round}, back to {left} of {did:?}");
            continue;
        }
        for _ in 0..2 {
            for (i, shot) in shots.iter().enumerate().rev().skip(1) {
                assert_eq!(order(&mut rig, &mut disk, &mut turn, "back", json!([root, "undo"])).0, i, "round {round}: it is refused");
                assert_eq!(disk.shot(), *shot, "round {round}, back to {i}");
            }
            for (i, shot) in shots.iter().enumerate().skip(1) {
                assert_eq!(order(&mut rig, &mut disk, &mut turn, "back", json!([root, "redo"])).0, i, "round {round}: it is refused");
                assert_eq!(disk.shot(), *shot, "round {round}, on to {i}");
            }
        }
        // a file that somebody wrote in is not thrown away with the folder it is in
        order(&mut rig, &mut disk, &mut turn, "create", json!([root, format!("{root}/last"), true]));
        fs::write(format!("{root}/last/theirs"), "words").unwrap();
        let (before, left) = (disk.shot(), order(&mut rig, &mut disk, &mut turn, "back", json!([root, "undo"])));
        assert_eq!((disk.shot(), left.1), (before, 0));
    }
    assert_eq!(kinds.len(), 5, "{kinds:?}");
    assert_eq!(rig.problems(), json!({}));
}
