use std::time::{Duration, Instant};

use plugins::{Calls, Error, Instance, Limits, Manifest, Place};
use serde_json::{Value, json};

fn limits() -> Limits {
    Limits {
        memory: 8 * 1024 * 1024,
        run: Duration::from_millis(100),
    }
}

fn start(script: &str, calls: Calls) -> Instance {
    Instance::start(script, "test", calls, limits()).expect("the script loads")
}

#[tokio::test]
async fn a_function_gets_its_argument_and_answers_with_data() {
    let plugin = start(
        r#"return { greet = function(who)
            return { text = "hello " .. who.name, tags = #who.tags, missing = who.nothing == nil }
        end }"#,
        Calls::default(),
    );
    let answer: Value = plugin
        .call(
            "greet",
            &json!({"name": "ada", "tags": ["a", "b"], "nothing": null}),
        )
        .await
        .unwrap();
    assert_eq!(
        answer,
        json!({"text": "hello ada", "tags": 2, "missing": true})
    );
    assert!(plugin.answers("greet"));
    assert!(!plugin.answers("other"));
}

#[tokio::test]
async fn a_call_that_waits_on_the_host_reads_as_a_plain_call() {
    let mut calls = Calls::default();
    calls.add("test", "later", |argument| async move {
        tokio::time::sleep(Duration::from_millis(30)).await;
        Ok(json!({ "got": argument }))
    });
    let plugin = start(
        r#"return { twice = function(value)
            local first = rufin.test.later(value)
            local second = rufin.test.later(first.got .. "!")
            return rufin.json.decode(rufin.json.encode({ said = second.got }))
        end }"#,
        calls,
    );
    // Two calls into one instance wait side by side.
    let began = Instant::now();
    let (one, two) = tokio::join!(
        plugin.call::<_, Value>("twice", "a"),
        plugin.call::<_, Value>("twice", "b")
    );
    assert_eq!(one.unwrap(), json!({"said": "a!"}));
    assert_eq!(two.unwrap(), json!({"said": "b!"}));
    assert!(
        began.elapsed() < Duration::from_millis(110),
        "{:?}",
        began.elapsed()
    );
}

#[tokio::test]
async fn the_script_reaches_nothing_but_what_it_is_handed() {
    let plugin = start(
        r#"return { reach = function()
            return { io = type(io), execute = type(os.execute), getenv = type(os.getenv),
                     require = type(require), loadstring = type(loadstring), rufin = type(rufin) }
        end }"#,
        Calls::default(),
    );
    let answer: Value = plugin.call("reach", &()).await.unwrap();
    // `require` loads only the plugin's own files.
    assert_eq!(
        answer,
        json!({"io": "nil", "execute": "nil", "getenv": "nil", "require": "function",
               "loadstring": "nil", "rufin": "table"})
    );
}

#[tokio::test]
async fn a_script_that_never_returns_is_stopped_and_the_plugin_stays_usable() {
    let plugin = start(
        r#"return {
            spin = function() while true do end end,
            hoard = function() local kept = {} while true do kept[#kept + 1] = string.rep("x", 65536) end end,
            fine = function() return 42 end,
        }"#,
        Calls::default(),
    );
    let began = Instant::now();
    assert_eq!(
        plugin.call::<_, Value>("spin", &()).await,
        Err(Error::TooLong)
    );
    assert!(
        began.elapsed() < Duration::from_secs(2),
        "{:?}",
        began.elapsed()
    );
    // The memory limit alone takes seconds to trip; the run limit ends a hoard first.
    let began = Instant::now();
    let hoard = plugin.call::<_, Value>("hoard", &()).await;
    assert!(
        matches!(hoard, Err(Error::TooLong | Error::TooMuchMemory)),
        "{hoard:?}"
    );
    assert!(
        began.elapsed() < Duration::from_secs(2),
        "{:?}",
        began.elapsed()
    );
    assert_eq!(plugin.call::<_, i64>("fine", &()).await, Ok(42));
}

#[tokio::test]
async fn waiting_on_the_host_is_not_the_scripts_running_time() {
    let mut calls = Calls::default();
    calls.add("test", "slow", |_| async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        Ok(Value::Null)
    });
    let plugin = start(
        "return { wait = function() rufin.test.slow() return true end }",
        calls,
    );
    assert_eq!(plugin.call::<_, bool>("wait", &()).await, Ok(true));
}

/// A host call is polled many times, and its own work inside one of them (a connection being
/// set up) may take longer than a script may run.
#[tokio::test]
async fn the_hosts_work_while_a_call_waits_is_not_the_scripts_running_time() {
    let mut calls = Calls::default();
    calls.add("test", "busy", |_| async {
        tokio::task::yield_now().await;
        std::thread::sleep(Duration::from_millis(300));
        tokio::task::yield_now().await;
        Ok(Value::Null)
    });
    let plugin = start(
        "return { wait = function() rufin.test.busy() return true end }",
        calls,
    );
    assert_eq!(plugin.call::<_, bool>("wait", &()).await, Ok(true));
    // The script's own time still counts afterwards.
    let plugin = start(
        "return { spin = function() rufin.test.busy() while true do end end }",
        {
            let mut calls = Calls::default();
            calls.add("test", "busy", |_| async {
                tokio::task::yield_now().await;
                Ok(Value::Null)
            });
            calls
        },
    );
    assert_eq!(
        plugin.call::<_, bool>("spin", &()).await,
        Err(Error::TooLong)
    );
}

#[tokio::test]
async fn a_failure_is_one_line_saying_what_went_wrong() {
    let mut calls = Calls::default();
    calls.add("test", "refuse", |_| async {
        Err("the host said no".to_owned())
    });
    let plugin = start(
        r#"return {
            raise = function() error("no such station") end,
            ask = function() return rufin.test.refuse() end,
            caught = function() local ok, why = pcall(rufin.test.refuse) return { ok = ok, why = tostring(why) } end,
        }"#,
        calls,
    );
    let Err(Error::Script(raised)) = plugin.call::<_, Value>("raise", &()).await else {
        panic!("the error is reported");
    };
    assert!(
        raised.ends_with("no such station") && !raised.contains('\n'),
        "{raised}"
    );
    let Err(Error::Script(refused)) = plugin.call::<_, Value>("ask", &()).await else {
        panic!("the host's refusal is reported");
    };
    assert!(refused.contains("the host said no"), "{refused}");
    let caught: Value = plugin.call("caught", &()).await.unwrap();
    assert_eq!(caught["ok"], json!(false));
    assert_eq!(
        plugin.call::<_, Value>("missing", &()).await,
        Err(Error::NoFunction("missing".into()))
    );
}

#[tokio::test]
async fn a_script_loads_its_other_files_once() {
    let mut calls = Calls::default();
    calls.file(
        "parts/names".into(),
        "loads = (loads or 0) + 1; return { greet = function(name) return 'hello ' .. name end }"
            .into(),
    );
    calls.file("loop".into(), "return require('loop')".into());
    let plugin = start(
        r#"local names = require("parts/names")
        return {
            greet = function() return require("parts/names").greet("ada") .. " " .. tostring(names == require("parts/names")) end,
            missing = function() return require("nothing") end,
            circle = function() return require("loop") end,
        }"#,
        calls,
    );
    assert_eq!(
        plugin.call::<_, String>("greet", &()).await.as_deref(),
        Ok("hello ada true")
    );
    assert!(plugin.call::<_, Value>("missing", &()).await.is_err());
    assert!(plugin.call::<_, Value>("circle", &()).await.is_err());
}

#[tokio::test]
async fn bytes_cross_to_the_host_and_back_as_strings() {
    let mut calls = Calls::default();
    calls.add_bytes("bytes", "reversed", |_, bytes| async move {
        let mut bytes = bytes.ok_or("no bytes")?;
        bytes.reverse();
        Ok(plugins::Handed::Bytes(bytes))
    });
    let plugin = start(
        r#"return {
            turn = function()
                local back = rufin.bytes.reversed({}, string.char(0, 255, 1, 128))
                return { string.byte(back, 1, -1) }
            end,
        }"#,
        calls,
    );
    assert_eq!(
        plugin.call::<_, Vec<u8>>("turn", &()).await,
        Ok(vec![128, 1, 255, 0])
    );
}

#[test]
fn a_script_must_return_its_functions() {
    let returned = Instance::start("return 1", "test", Calls::default(), limits());
    assert!(matches!(returned, Err(Error::Script(_))));
    let broken = Instance::start("return {", "test", Calls::default(), limits());
    assert!(matches!(broken, Err(Error::Script(_))));
}

const MANIFEST: &str = r#"
id = "radio"
name = "Radio directory"
version = "1.0.0"
level = 1
summary = "Finds stations in a directory."

[[adds]]
place = "station-search"

[access]
internet = ["radio-browser.info"]
"#;

#[test]
fn a_manifest_says_what_the_plugin_adds_and_reaches() {
    let manifest = Manifest::parse(MANIFEST).unwrap();
    assert_eq!(manifest.id.as_str(), "radio");
    assert_eq!(manifest.adds, [Place::StationSearch]);
    assert!(manifest.access.reaches("radio-browser.info"));
    assert!(manifest.access.reaches("all.api.Radio-Browser.info"));
    assert!(!manifest.access.reaches("notradio-browser.info"));
    assert!(!manifest.access.reaches("radio-browser.info.example.org"));
}

#[test]
fn a_manifest_for_a_newer_rufin_is_refused_by_its_level() {
    let newer = MANIFEST.replace("level = 1", "level = 7") + "\n[something_new]\nkey = 1\n";
    assert_eq!(
        Manifest::parse(&newer),
        Err(Error::NeedsNewerRufin { level: 7 })
    );
    // At a level this Rufin knows, a key it does not know is a mistake.
    let unknown = MANIFEST.to_owned() + "\n[something_new]\nkey = 1\n";
    assert!(matches!(Manifest::parse(&unknown), Err(Error::Manifest(_))));
    let named = MANIFEST.replace(r#"id = "radio""#, r#"id = "Radio Directory""#);
    assert!(matches!(Manifest::parse(&named), Err(Error::Manifest(_))));
}
