//! Checks a plugin as Rufin reads it, for a plugin source's CI such as Rufin's plugin
//! repository.
//!
//!     rufin-plugin-check FOLDER [BEFORE]
//!
//! FOLDER is the plugin's folder; BEFORE, when given, the folder of the version it replaces.
//! Prints what Rufin reads of it as JSON: its id, name, version, summary, tags (named in English,
//! a language's in that language), author, repository and license, what it may reach, and what it
//! may reach that BEFORE may not. A plugin Rufin would not read, or that could not be listed
//! (`Manifest::listing_problems`), fails with the reason.

use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

use plugins::Manifest;

fn read(folder: &Path) -> Result<Manifest, String> {
    let text = std::fs::read_to_string(folder.join("plugin.toml"))
        .map_err(|error| format!("plugin.toml: {error}"))?;
    let manifest = Manifest::parse(&text).map_err(|error| error.to_string())?;
    if !folder.join("main.luau").is_file() {
        return Err("it has no main.luau".into());
    }
    Ok(manifest)
}

/// Says `line` on standard output, or on standard error for a failure.
fn say(failure: bool, line: &str) {
    let _ = if failure {
        writeln!(std::io::stderr().lock(), "{line}")
    } else {
        writeln!(std::io::stdout().lock(), "{line}")
    };
}

fn main() -> ExitCode {
    let folders: Vec<String> = std::env::args().skip(1).collect();
    if folders.is_empty() || folders.len() > 2 {
        say(true, "rufin-plugin-check FOLDER [BEFORE]");
        return ExitCode::from(2);
    }
    let checked = read(Path::new(&folders[0])).and_then(|manifest| {
        let problems = manifest.listing_problems();
        if !problems.is_empty() {
            return Err(problems.join("\n"));
        }
        let before = folders
            .get(1)
            .map(|before| read(Path::new(before)))
            .transpose();
        Ok((
            manifest,
            before.map_err(|error| format!("the version before: {error}"))?,
        ))
    });
    match checked {
        Ok((manifest, before)) => {
            let report = serde_json::json!({
                "id": manifest.id.as_str(),
                "name": manifest.name,
                "version": manifest.version,
                "summary": manifest.summary,
                "tags": (manifest.tags.iter()).filter_map(|tag| plugins::tag_name(tag)).collect::<Vec<_>>(),
                "author": manifest.author,
                "repository": manifest.repository,
                "license": manifest.license,
                "access": manifest.access_lines(),
                "asks_more": before.map(|before| before.asks_more(&manifest)),
            });
            say(false, &report.to_string());
            ExitCode::SUCCESS
        }
        Err(error) => {
            say(true, &error);
            ExitCode::FAILURE
        }
    }
}
