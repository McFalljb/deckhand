//! What is in the store when a core begins.

use crate::model::{Model, rows::State};

/// Whoever adds a table adds an example of its rows, and nobody changes one that is there: an older or a newer core wrote
/// it. `stored/<table>.jsonl` has a key and its row on each line.
#[test]
fn every_row_that_was_ever_written_can_be_read() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/src/stored");
    let mut model = Model::new(&crate::ALL);
    let mut names = std::collections::BTreeSet::new();
    model.each_table_mut(&mut |table| {
        let Some(name) = table.kept().filter(|name| !name.starts_with("probe")) else { return };
        assert!(names.insert(name.to_string()), "two tables are called {name}");
        let lines = std::fs::read_to_string(format!("{folder}/{name}.jsonl")).unwrap_or_else(|_| panic!("there is no example of {name}: stored/{name}.jsonl"));
        assert!(!lines.is_empty(), "{name} has no example");
        for line in lines.lines() {
            let [key, row]: [Box<serde_json::value::RawValue>; 2] = serde_json::from_str(line).unwrap();
            assert!(table.load(key.get(), row.get()), "{name} can't be read any more: {line}");
        }
    });
    let files = std::fs::read_dir(folder).unwrap().map(|file| file.unwrap().path().file_stem().unwrap().to_str().unwrap().to_string());
    assert_eq!(files.collect::<std::collections::BTreeSet<_>>(), names);
    // And a change of any of them is followed, in whichever domain it is.
    let mut followed: std::collections::BTreeSet<_> = model.follows_each_change().into_iter().map(String::from).collect();
    model.engine.each_table(&mut |table| followed.extend(table.kept().map(String::from)));
    assert_eq!(followed, names);
}
