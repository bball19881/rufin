//! `help.json` and the routes stay in step: every entry names a route this crate serves, and
//! every `/api` route has an entry on its path. What an entry says is not checked here.

use std::path::Path;

const METHODS: [&str; 5] = ["get", "post", "put", "patch", "delete"];
const ANY: &str = "*";

/// Each `.route("path", ...)` in the crate's sources, with the methods its `get(..).post(..)`
/// chain names. A chain that another function builds or starts may serve any method, which
/// `ANY` stands for.
fn declared(directory: &Path, routes: &mut Vec<(String, Vec<String>)>) {
    for entry in std::fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            declared(&path, routes);
            continue;
        }
        if path.extension().is_none_or(|extension| extension != "rs") {
            continue;
        }
        let source = std::fs::read_to_string(&path).unwrap();
        for call in source.split(".route(").skip(1) {
            let call = call.trim_start();
            let Some(call) = call.strip_prefix('"') else {
                continue;
            };
            let Some((route, rest)) = call.split_once('"') else {
                continue;
            };
            // The method chain ends where the call's own parenthesis closes.
            let mut depth = 1;
            let mut methods = Vec::new();
            let mut word = String::new();
            for character in rest.chars() {
                match character {
                    '(' => {
                        if depth == 1 && METHODS.contains(&word.as_str()) {
                            methods.push(word.to_uppercase());
                        } else if depth == 1 && !word.is_empty() {
                            methods.push(ANY.to_owned());
                        }
                        depth += 1;
                        word.clear();
                    }
                    ')' => {
                        depth -= 1;
                        word.clear();
                        if depth == 0 {
                            break;
                        }
                    }
                    character if character.is_alphanumeric() || character == '_' => {
                        word.push(character)
                    }
                    _ => word.clear(),
                }
            }
            routes.push((route.to_owned(), methods));
        }
    }
}

/// Whether an entry's path is the declared `route`: a `{name}` segment of the route takes any
/// segment, as the `ID` an entry writes there.
fn same_path(route: &str, entry: &str) -> bool {
    let (route, entry) = (route.split('/'), entry.split('/'));
    route.clone().count() == entry.clone().count()
        && route
            .zip(entry)
            .all(|(route, entry)| route == entry || route.starts_with('{'))
}

#[test]
fn every_route_has_an_entry_and_every_entry_a_route() {
    let mut routes = Vec::new();
    declared(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut routes,
    );
    let help: serde_json::Value = serde_json::from_str(include_str!("../src/help.json")).unwrap();
    let entries = help["routes"]
        .as_object()
        .unwrap()
        .keys()
        .filter_map(|key| key.split_once(' '))
        .filter(|(method, _)| METHODS.contains(&method.to_lowercase().as_str()))
        .map(|(method, path)| (method, path.split('?').next().unwrap()))
        .collect::<Vec<_>>();
    let without_route = entries
        .iter()
        .filter(|(method, path)| {
            !routes.iter().any(|(route, methods)| {
                same_path(route, path)
                    && methods.iter().any(|known| known == method || known == ANY)
            })
        })
        .collect::<Vec<_>>();
    assert!(
        without_route.is_empty(),
        "help.json describes routes the controller does not serve: {without_route:?}"
    );
    let without_entry = routes
        .iter()
        .map(|(route, _)| route)
        .filter(|route| route.starts_with("/api"))
        .filter(|route| !entries.iter().any(|(_, path)| same_path(route, path)))
        .collect::<Vec<_>>();
    assert!(
        without_entry.is_empty(),
        "routes without an entry in help.json: {without_entry:?}"
    );
}
