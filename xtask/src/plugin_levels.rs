//! The plugin API by level, in `crates/plugins/levels.toml`: the names a plugin can rely on, read
//! from Rufin's code, and the level that added each. Generation puts a name the code has into the
//! newest level while it has not shipped, and into a new level once it has; release preparation
//! marks the newest level shipped. A shipped level never changes, and a shipped name that is gone
//! stops generation: a level only adds, so a plugin written for one keeps working.
//!
//! The names are the calls `rufin.d.luau` declares (a test in rufin-core keeps them the calls a
//! script gets), the places, the manifest's keys, the kinds of setting, and the rows an action
//! and a link can be on. What a call or place does is not here: a change in meaning without a
//! change of name is for review.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use syn::visit::Visit;
use toml_edit::{Array, DocumentMut, Item, Table, value};

use crate::Result;
use crate::process::repo_root;

const RECORD: &str = "crates/plugins/levels.toml";

const HEADER: &str = "\
# The plugin API by level, written by `just generate` from Rufin's code (xtask/src/plugin_levels.rs):
# what each level added of the calls in rufin.d.luau, the places, the manifest's keys, the kinds of
# setting, and the rows an action and a link can be on. Release preparation marks the newest level
# shipped; a shipped level never changes, and what is added after it goes into a new level, which
# is plugins::LEVEL. A plugin declares the level it needs, and a Rufin that knows less refuses it.
";

/// The manifest's structs, by the key that holds them: their fields are its keys.
const KEYS: &[(&str, &str, &str)] = &[
    ("crates/plugins/src/manifest.rs", "Written", ""),
    ("crates/plugins/src/manifest.rs", "Addition", "adds."),
    ("crates/plugins/src/manifest.rs", "Access", "access."),
    ("crates/plugins/src/manifest.rs", "SiteLink", "link."),
    ("crates/plugins/src/manifest.rs", "RowAction", "action."),
    ("crates/plugins/src/manifest.rs", "WrittenTimer", "timer."),
    ("crates/plugins/src/manifest.rs", "SignIn", "sign_in."),
    ("crates/plugins/src/fields.rs", "WrittenField", "setting."),
    (
        "crates/plugins/src/fields.rs",
        "WrittenWhen",
        "setting.when.",
    ),
    ("crates/plugins/src/fields.rs", "Choice", "setting.choices."),
];

/// Enums a manifest names by their variants, in kebab case.
const VARIANTS: &[(&str, &str, &str)] = &[
    ("crates/plugins/src/manifest.rs", "Place", "place"),
    ("crates/plugins/src/manifest.rs", "RowKind", "action-row"),
    ("crates/plugins/src/manifest.rs", "Linked", "link-row"),
];

pub(crate) fn command(args: Vec<String>) -> Result<()> {
    match args.as_slice() {
        [] => write(false),
        [check] if check == "--check" => write(true),
        _ => Err("usage: xtask generate plugin-levels [--check]".into()),
    }
}

/// Writes the record from the code, or with `check` says whether it would change.
pub(crate) fn write(check: bool) -> Result<()> {
    let root = repo_root()?;
    let names = names(&root)?;
    let path = root.join(RECORD);
    let written = fs::read_to_string(&path).unwrap_or_default();
    let levels = levels(&written)?;
    let text = render(&placed(levels, &names)?);
    if check {
        if text != written {
            return Err(format!("{RECORD} is not current; run `just generate`").into());
        }
        return Ok(());
    }
    if text != written {
        fs::write(&path, text)?;
    }
    Ok(())
}

/// Marks the newest level shipped in `version`, for release preparation.
pub(crate) fn ship(version: &str) -> Result<()> {
    write(false)?;
    let path = repo_root()?.join(RECORD);
    let mut levels = levels(&fs::read_to_string(&path)?)?;
    if let Some(newest) = levels.last_mut().filter(|level| level.shipped.is_none()) {
        newest.fingerprint = Some(fingerprint(&newest.names));
        newest.shipped = Some(version.to_owned());
        fs::write(&path, render(&levels))?;
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq)]
struct Level {
    number: u32,
    shipped: Option<String>,
    fingerprint: Option<String>,
    names: BTreeSet<String>,
}

/// The levels with every name the code has placed: a shipped level as it is, the rest in the
/// newest one, which is a new one when the newest has shipped.
fn placed(mut levels: Vec<Level>, names: &BTreeSet<String>) -> Result<Vec<Level>> {
    let mut shipped = BTreeSet::new();
    for level in levels.iter().filter(|level| level.shipped.is_some()) {
        if level.fingerprint.as_deref() != Some(fingerprint(&level.names).as_str()) {
            return Err(format!(
                "level {} of {RECORD} was changed after it shipped in {}; a shipped level stays as it is",
                level.number,
                level.shipped.as_deref().unwrap_or_default(),
            )
            .into());
        }
        if let Some(gone) = level.names.iter().find(|name| !names.contains(*name)) {
            return Err(format!(
                "`{gone}` shipped in plugin level {} and is gone from the code: a level only adds, \
                 so a plugin that uses it would break",
                level.number
            )
            .into());
        }
        shipped.extend(level.names.iter().cloned());
    }
    let added: BTreeSet<String> = names.difference(&shipped).cloned().collect();
    levels.retain(|level| level.shipped.is_some());
    if !added.is_empty() {
        levels.push(Level {
            number: levels.last().map_or(1, |level| level.number + 1),
            shipped: None,
            fingerprint: None,
            names: added,
        });
    }
    Ok(levels)
}

/// A level's names in one line each, hashed with 64-bit FNV-1a: enough to tell an edit.
fn fingerprint(names: &BTreeSet<String>) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in names.iter().flat_map(|name| name.bytes().chain([b'\n'])) {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn levels(text: &str) -> Result<Vec<Level>> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    let document: DocumentMut = text.parse()?;
    let Some(tables) = document.get("level").and_then(Item::as_array_of_tables) else {
        return Ok(Vec::new());
    };
    let text_of =
        |table: &Table, key: &str| table.get(key).and_then(Item::as_str).map(str::to_owned);
    tables
        .iter()
        .map(|table| {
            let number = (table.get("number").and_then(Item::as_integer))
                .ok_or(format!("a level of {RECORD} has no number"))?;
            let names = (table.get("names").and_then(Item::as_array))
                .map(|names| {
                    names
                        .iter()
                        .filter_map(|name| name.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            Ok(Level {
                number: u32::try_from(number)?,
                shipped: text_of(table, "shipped"),
                fingerprint: text_of(table, "fingerprint"),
                names,
            })
        })
        .collect()
}

fn render(levels: &[Level]) -> String {
    let mut document = DocumentMut::new();
    let mut tables = toml_edit::ArrayOfTables::new();
    for level in levels {
        let mut table = Table::new();
        table.insert("number", value(i64::from(level.number)));
        if let (Some(shipped), Some(fingerprint)) = (&level.shipped, &level.fingerprint) {
            table.insert("shipped", value(shipped.as_str()));
            table.insert("fingerprint", value(fingerprint.as_str()));
        }
        let mut names = Array::new();
        for name in &level.names {
            let mut item = toml_edit::Value::from(name.as_str());
            item.decor_mut().set_prefix("\n    ");
            names.push_formatted(item);
        }
        names.set_trailing("\n");
        names.set_trailing_comma(true);
        table.insert("names", value(names));
        tables.push(table);
    }
    document.insert("level", Item::ArrayOfTables(tables));
    format!("{HEADER}\n{document}")
}

/// Every name a plugin can rely on, as the code has it now.
fn names(root: &Path) -> Result<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    for (group, call) in declared_calls(&fs::read_to_string(root.join("rufin.d.luau"))?)? {
        names.insert(format!("call {group}.{call}"));
    }
    for (file, structure, prefix) in KEYS {
        let fields = struct_fields(&parse(root, file)?, structure)
            .ok_or(format!("{file} has no struct {structure}"))?;
        names.extend(
            fields
                .into_iter()
                .map(|field| format!("key {prefix}{field}")),
        );
    }
    for (file, enumeration, kind) in VARIANTS {
        let variants = enum_variants(&parse(root, file)?, enumeration)
            .ok_or(format!("{file} has no enum {enumeration}"))?;
        names.extend(
            variants
                .into_iter()
                .map(|variant| format!("{kind} {}", kebab(&variant))),
        );
    }
    let kinds = setting_kinds(&parse(root, "crates/plugins/src/fields.rs")?);
    if kinds.is_empty() {
        return Err("crates/plugins/src/fields.rs reads no kinds of setting".into());
    }
    names.extend(kinds.into_iter().map(|kind| format!("setting-kind {kind}")));
    Ok(names)
}

fn parse(root: &Path, file: &str) -> Result<syn::File> {
    Ok(syn::parse_file(&fs::read_to_string(root.join(file))?)?)
}

/// The calls of rufin.d.luau's `declare rufin` block, by group and name.
fn declared_calls(definitions: &str) -> Result<Vec<(String, String)>> {
    let mut lines = definitions.lines();
    if !lines.any(|line| line == "declare rufin: {") {
        return Err("rufin.d.luau declares no rufin".into());
    }
    let mut calls = Vec::new();
    let mut group = String::new();
    for line in lines.take_while(|line| *line != "}") {
        let name = |indent: &str| {
            let rest = line.strip_prefix(indent)?;
            (!rest.starts_with(' ') && !rest.starts_with("--")).then(|| rest.split(':').next())?
        };
        if let Some(name) = name("    ") {
            group = name.to_owned();
        } else if let Some(name) = name("        ") {
            calls.push((group.clone(), name.to_owned()));
        }
    }
    Ok(calls)
}

/// A struct's fields as a manifest writes them: by their serde `rename`, else their name.
fn struct_fields(file: &syn::File, name: &str) -> Option<Vec<String>> {
    file.items.iter().find_map(|item| match item {
        syn::Item::Struct(structure) if structure.ident == name => Some(
            structure
                .fields
                .iter()
                .filter_map(|field| {
                    let mut renamed = None;
                    for attribute in field
                        .attrs
                        .iter()
                        .filter(|attribute| attribute.path().is_ident("serde"))
                    {
                        let _ = attribute.parse_nested_meta(|meta| {
                            if meta.path.is_ident("rename") {
                                let text: syn::LitStr = meta.value()?.parse()?;
                                renamed = Some(text.value());
                            } else if meta.input.peek(syn::Token![=]) {
                                let _: syn::Expr = meta.value()?.parse()?;
                            }
                            Ok(())
                        });
                    }
                    renamed.or_else(|| field.ident.as_ref().map(ToString::to_string))
                })
                .collect(),
        ),
        _ => None,
    })
}

fn enum_variants(file: &syn::File, name: &str) -> Option<Vec<String>> {
    file.items.iter().find_map(|item| match item {
        syn::Item::Enum(enumeration) if enumeration.ident == name => Some(
            enumeration
                .variants
                .iter()
                .map(|variant| variant.ident.to_string())
                .collect(),
        ),
        _ => None,
    })
}

fn kebab(name: &str) -> String {
    let mut text = String::new();
    for (index, letter) in name.chars().enumerate() {
        if letter.is_uppercase() && index > 0 {
            text.push('-');
        }
        text.extend(letter.to_lowercase());
    }
    text
}

/// The kinds of setting fields.rs reads: the text the match on a field's `kind` answers for.
fn setting_kinds(file: &syn::File) -> BTreeSet<String> {
    struct Kinds(BTreeSet<String>);
    impl<'a> Visit<'a> for Kinds {
        fn visit_expr_match(&mut self, matched: &'a syn::ExprMatch) {
            // `field.kind.as_str()`
            let on_kind = matches!(&*matched.expr, syn::Expr::MethodCall(call)
                if call.method == "as_str"
                    && matches!(&*call.receiver, syn::Expr::Field(field)
                        if matches!(&field.member, syn::Member::Named(name) if name == "kind")));
            if on_kind {
                for arm in &matched.arms {
                    if let syn::Pat::Lit(literal) = &arm.pat
                        && let syn::Lit::Str(text) = &literal.lit
                    {
                        self.0.insert(text.value());
                    }
                }
            }
            syn::visit::visit_expr_match(self, matched);
        }
    }
    let mut kinds = Kinds(BTreeSet::new());
    kinds.visit_file(file);
    kinds.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn names_go_into_the_open_level_and_a_new_one_after_shipping() {
        let first = placed(Vec::new(), &named(&["call a.b", "place lyrics"])).unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].number, 1);

        // Still open: a name added or dropped changes level 1.
        let open = placed(first.clone(), &named(&["call a.b", "call a.c"])).unwrap();
        assert_eq!(
            open,
            vec![Level {
                names: named(&["call a.b", "call a.c"]),
                ..first[0].clone()
            }]
        );

        // Shipped: what comes next is level 2, and level 1 stays.
        let mut shipped = open.clone();
        shipped[0].fingerprint = Some(fingerprint(&shipped[0].names));
        shipped[0].shipped = Some("0.23.0".into());
        let next = placed(
            shipped.clone(),
            &named(&["call a.b", "call a.c", "call a.d"]),
        )
        .unwrap();
        assert_eq!(next[0], shipped[0]);
        assert_eq!(next[1].number, 2);
        assert_eq!(next[1].names, named(&["call a.d"]));
        assert_eq!(placed(shipped.clone(), &shipped[0].names).unwrap(), shipped);
    }

    #[test]
    fn a_shipped_name_cannot_go_or_be_edited() {
        let mut shipped = vec![Level {
            number: 1,
            shipped: Some("0.23.0".into()),
            fingerprint: None,
            names: named(&["call a.b", "call a.c"]),
        }];
        shipped[0].fingerprint = Some(fingerprint(&shipped[0].names));
        let gone = placed(shipped.clone(), &named(&["call a.b"]))
            .unwrap_err()
            .to_string();
        assert!(gone.contains("call a.c"), "{gone}");

        shipped[0].names.insert("call a.z".into());
        let edited = placed(shipped, &named(&["call a.b", "call a.c", "call a.z"])).unwrap_err();
        assert!(
            edited.to_string().contains("changed after it shipped"),
            "{edited}"
        );
    }

    #[test]
    fn the_record_reads_back_as_written() {
        let levels = vec![
            Level {
                number: 1,
                shipped: Some("0.23.0".into()),
                fingerprint: Some(fingerprint(&named(&["call a.b"]))),
                names: named(&["call a.b"]),
            },
            Level {
                number: 2,
                shipped: None,
                fingerprint: None,
                names: named(&["place search"]),
            },
        ];
        assert_eq!(super::levels(&render(&levels)).unwrap(), levels);
    }
}
