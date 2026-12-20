//! One running plugin: a sandboxed Luau instance, the calls its host hands it, and its limits.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use mlua::chunk::ChunkMode;
use mlua::serde::SerializeOptions;
use mlua::{Function, Lua, LuaSerdeExt, LuaString, RegistryKey, Table, Value, VmState};
use parking_lot::Mutex;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::Error;

/// What a call hands back to the script: a value, or bytes, which the script has as a string.
pub enum Handed {
    Value(serde_json::Value),
    Bytes(Vec<u8>),
    /// A table whose fields are handed each as it is: bytes among values.
    Fields(Vec<(&'static str, Handed)>),
}

/// The Lua value of what a call hands back.
fn handed(lua: &Lua, answer: Handed) -> mlua::Result<Value> {
    match answer {
        Handed::Value(answer) => lua.to_value_with(&answer, options()),
        Handed::Bytes(bytes) => lua.create_string(bytes).map(Value::String),
        Handed::Fields(fields) => {
            let table = lua.create_table()?;
            for (name, field) in fields {
                table.set(name, handed(lua, field)?)?;
            }
            Ok(Value::Table(table))
        }
    }
}

type CallFuture = Pin<Box<dyn Future<Output = Result<Handed, String>> + Send>>;
type Call = Arc<dyn Fn(serde_json::Value, Option<Vec<u8>>) -> CallFuture + Send + Sync>;

/// The calls a host hands a plugin. The script reaches each as `rufin.<group>.<name>(argument)`;
/// one that waits on the host reads as a plain call there.
#[derive(Default)]
pub struct Calls(
    Vec<(&'static str, &'static str, Call)>,
    /// The script's other files, by the name `require` takes.
    Vec<(String, String)>,
);

impl Calls {
    pub fn add<F, Answer>(&mut self, group: &'static str, name: &'static str, call: F)
    where
        F: Fn(serde_json::Value) -> Answer + Send + Sync + 'static,
        Answer: Future<Output = Result<serde_json::Value, String>> + Send + 'static,
    {
        self.add_bytes(group, name, move |argument, _| {
            let answer = call(argument);
            async move { answer.await.map(Handed::Value) }
        });
    }

    /// The calls it holds, by group and name.
    pub fn names(&self) -> impl Iterator<Item = (&'static str, &'static str)> + '_ {
        self.0.iter().map(|(group, name, _)| (*group, *name))
    }

    /// Another file of the script, which it loads with `require(name)`: once, as text, in the
    /// same sandbox.
    pub fn file(&mut self, name: String, source: String) {
        self.1.push((name, source));
    }

    /// A call that takes or hands back bytes: the script passes them as a string after the
    /// argument, `rufin.<group>.<name>(argument, bytes)`, and has bytes handed back as one.
    /// A string passed alone arrives as the argument when it is text and as bytes when not.
    pub fn add_bytes<F, Answer>(&mut self, group: &'static str, name: &'static str, call: F)
    where
        F: Fn(serde_json::Value, Option<Vec<u8>>) -> Answer + Send + Sync + 'static,
        Answer: Future<Output = Result<Handed, String>> + Send + 'static,
    {
        self.0.push((
            group,
            name,
            Arc::new(move |argument, bytes| Box::pin(call(argument, bytes))),
        ));
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// The most memory the instance may hold.
    pub memory: usize,
    /// How long the script may run without waiting on its host. This is what stops a script
    /// that never returns; the memory limit alone takes seconds to trip. What it waits on its
    /// host for takes as long as it takes.
    pub run: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            memory: 64 * 1024 * 1024,
            run: Duration::from_millis(250),
        }
    }
}

/// When the script last started running, so the interrupt can tell how long it has run. Time
/// spent in the host's calls does not count.
struct Clock {
    origin: Instant,
    /// Milliseconds since `origin`, plus one; zero while the script is not running.
    started: AtomicU64,
    limit: u64,
    tripped: AtomicBool,
    /// The call that runs now, when one does.
    running: Mutex<Option<Arc<Waiting>>>,
}

/// Whether one call into the script waits on its host. Such a call is polled many times, and
/// what the host does inside those polls is not the script's time.
#[derive(Default)]
struct Waiting(AtomicBool);

impl Clock {
    /// Runs one stretch of a call. The script's time counts in it, unless the call waits on
    /// the host, and again from where the host answers.
    fn run<T>(&self, call: &Arc<Waiting>, stretch: impl FnOnce() -> T) -> T {
        *self.running.lock() = Some(Arc::clone(call));
        if !call.0.load(Ordering::Relaxed) {
            self.begin();
        }
        let result = stretch();
        self.end();
        *self.running.lock() = None;
        result
    }

    fn begin(&self) {
        self.started.store(
            self.origin.elapsed().as_millis() as u64 + 1,
            Ordering::Relaxed,
        );
    }

    fn end(&self) {
        self.started.store(0, Ordering::Relaxed);
    }

    fn over(&self) -> bool {
        let started = self.started.load(Ordering::Relaxed);
        let over =
            started != 0 && self.origin.elapsed().as_millis() as u64 + 1 - started > self.limit;
        if over {
            self.tripped.store(true, Ordering::Relaxed);
        }
        over
    }
}

/// The script's clock stands still while the host works for it, however many polls that takes,
/// and runs again when the script has its answer.
struct HostWork {
    clock: Arc<Clock>,
    /// The call the host works for.
    call: Option<Arc<Waiting>>,
}

impl HostWork {
    fn begin(clock: &Arc<Clock>) -> Self {
        let call = clock.running.lock().clone();
        if let Some(call) = &call {
            call.0.store(true, Ordering::Relaxed);
        }
        clock.end();
        Self {
            clock: Arc::clone(clock),
            call,
        }
    }
}

impl Drop for HostWork {
    fn drop(&mut self) {
        let Some(call) = &self.call else {
            return;
        };
        call.0.store(false, Ordering::Relaxed);
        // The script goes on from here. A call given up while it waited does not: it is
        // dropped outside its turn.
        let runs = self
            .clock
            .running
            .lock()
            .as_ref()
            .is_some_and(|running| Arc::ptr_eq(running, call));
        if runs {
            self.clock.begin();
        }
    }
}

/// Polls one call into the script. Calls of one instance take turns, so the clock always
/// belongs to the one that runs.
struct Turn<F> {
    call: Pin<Box<F>>,
    waiting: Arc<Waiting>,
    clock: Arc<Clock>,
    turns: Arc<Mutex<()>>,
}

impl<F: Future> Future for Turn<F> {
    type Output = F::Output;

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let (clock, turns) = (Arc::clone(&self.clock), Arc::clone(&self.turns));
        let waiting = Arc::clone(&self.waiting);
        let _turn = turns.lock();
        clock.run(&waiting, || self.call.as_mut().poll(context))
    }
}

/// JSON's null is no value in a script, and an array is a plain list.
const fn options() -> SerializeOptions {
    SerializeOptions::new()
        .serialize_none_to_null(false)
        .serialize_unit_to_null(false)
        .set_array_metatable(false)
}

pub struct Instance {
    lua: Lua,
    functions: RegistryKey,
    clock: Arc<Clock>,
    turns: Arc<Mutex<()>>,
}

impl Instance {
    /// Runs `script` once. It returns the table of functions its host may call.
    ///
    /// The host's calls go in before the sandbox closes the globals. The script is loaded as
    /// text only: compiled bytecode is not checked by Luau and must never come from outside.
    pub fn start(script: &str, name: &str, calls: Calls, limits: Limits) -> Result<Self, Error> {
        let clock = Arc::new(Clock {
            origin: Instant::now(),
            started: AtomicU64::new(0),
            limit: limits.run.as_millis() as u64,
            tripped: AtomicBool::new(false),
            running: Mutex::new(None),
        });
        let lua = Lua::new();
        let set_up = || -> mlua::Result<RegistryKey> {
            let rufin = lua.create_table()?;
            for (group, call_name, call) in calls.0 {
                let table = match rufin.get::<Option<Table>>(group)? {
                    Some(table) => table,
                    None => {
                        let table = lua.create_table()?;
                        rufin.set(group, &table)?;
                        table
                    }
                };
                let clock = Arc::clone(&clock);
                let function = lua.create_async_function(
                    move |lua, (argument, bytes): (Value, Option<LuaString>)| {
                        let (call, clock) = (Arc::clone(&call), Arc::clone(&clock));
                        async move {
                            let _host = HostWork::begin(&clock);
                            // A lone string that is no text is bytes.
                            let (argument, bytes) = match (argument, bytes) {
                                (Value::String(only), None) if only.to_str().is_err() => {
                                    (Value::Nil, Some(only))
                                }
                                given => given,
                            };
                            let argument: serde_json::Value = lua.from_value(argument)?;
                            let bytes = bytes.map(|bytes| bytes.as_bytes().to_vec());
                            handed(
                                &lua,
                                call(argument, bytes).await.map_err(mlua::Error::runtime)?,
                            )
                        }
                    },
                )?;
                table.set(call_name, function)?;
            }
            let json = lua.create_table()?;
            let decoding = Arc::clone(&clock);
            json.set(
                "decode",
                lua.create_function(move |lua, text: LuaString| {
                    let _host = HostWork::begin(&decoding);
                    let value: serde_json::Value =
                        serde_json::from_slice(&text.as_bytes()).map_err(mlua::Error::runtime)?;
                    lua.to_value_with(&value, options())
                })?,
            )?;
            let encoding = Arc::clone(&clock);
            json.set(
                "encode",
                lua.create_function(move |lua, value: Value| {
                    let _host = HostWork::begin(&encoding);
                    let value: serde_json::Value = lua.from_value(value)?;
                    serde_json::to_string(&value).map_err(mlua::Error::runtime)
                })?,
            )?;
            rufin.set("json", json)?;

            let globals = lua.globals();
            globals.set("rufin", rufin)?;
            // The binding installs both by default; its `require` would read files. Ours hands
            // out the plugin's own files, which the host read.
            let (files, loaded, plugin) = (calls.1, lua.create_table()?, name.to_owned());
            let require = lua.create_function(move |lua, name: String| {
                if let Some(module) = loaded.get::<Option<Value>>(name.as_str())? {
                    return match module {
                        Value::Boolean(false) => {
                            Err(mlua::Error::runtime(format!("{name} requires itself")))
                        }
                        module => Ok(module),
                    };
                }
                let source = (files.iter())
                    .find(|(file, _)| *file == name)
                    .map(|(_, source)| source)
                    .ok_or_else(|| {
                        mlua::Error::runtime(format!("the plugin has no file {name}"))
                    })?;
                loaded.set(name.as_str(), false)?;
                let module = lua
                    .load(source)
                    .set_mode(ChunkMode::Text)
                    .set_name(format!("={plugin}/{name}"))
                    .eval::<Value>()?;
                // A file that returns nothing was still loaded.
                let module = match module {
                    Value::Nil => Value::Boolean(true),
                    module => module,
                };
                loaded.set(name.as_str(), &module)?;
                Ok(module)
            })?;
            globals.set("require", require)?;
            globals.set("loadstring", Value::Nil)?;
            lua.sandbox(true)?;
            lua.set_memory_limit(limits.memory)?;
            let running = Arc::clone(&clock);
            lua.set_interrupt(move |_| {
                if running.over() {
                    Err(mlua::Error::runtime("ran too long"))
                } else {
                    Ok(VmState::Continue)
                }
            });

            let returned = clock.run(&Arc::default(), || {
                lua.load(script)
                    .set_mode(ChunkMode::Text)
                    .set_name(format!("={name}"))
                    .eval::<Value>()
            });
            match returned? {
                Value::Table(functions) => lua.create_registry_value(functions),
                _ => Err(mlua::Error::runtime(
                    "the script must return a table of its functions",
                )),
            }
        };
        let functions = set_up().map_err(|error| failure(&clock, error))?;
        Ok(Self {
            lua,
            functions,
            clock,
            turns: Arc::new(Mutex::new(())),
        })
    }

    /// Whether the script returned a function of this name.
    pub fn answers(&self, function: &str) -> bool {
        self.function(function).is_ok()
    }

    fn function(&self, name: &str) -> Result<Function, Error> {
        let functions: Table = self
            .lua
            .registry_value(&self.functions)
            .map_err(|error| failure(&self.clock, error))?;
        match functions.get::<Value>(name) {
            Ok(Value::Function(function)) => Ok(function),
            _ => Err(Error::NoFunction(name.to_owned())),
        }
    }

    /// Calls one of the script's functions with `argument` and reads its answer as `Answer`.
    pub async fn call<Argument, Answer>(
        &self,
        function: &str,
        argument: &Argument,
    ) -> Result<Answer, Error>
    where
        Argument: Serialize + ?Sized,
        Answer: DeserializeOwned,
    {
        let call = {
            let function = self.function(function)?;
            let argument = self
                .lua
                .to_value_with(argument, options())
                .map_err(|error| failure(&self.clock, error))?;
            function.call_async::<Value>(argument)
        };
        let turn = Turn {
            call: Box::pin(call),
            waiting: Arc::default(),
            clock: Arc::clone(&self.clock),
            turns: Arc::clone(&self.turns),
        };
        let answer = turn.await.map_err(|error| failure(&self.clock, error))?;
        self.lua
            .from_value(answer)
            .map_err(|error| Error::Script(format!("its answer has the wrong shape: {error}")))
    }
}

/// What went wrong, as one line without the binding's own prefixes and traceback.
fn failure(clock: &Clock, error: mlua::Error) -> Error {
    if clock.tripped.swap(false, Ordering::Relaxed) {
        return Error::TooLong;
    }
    if matches!(error, mlua::Error::MemoryError(_)) {
        return Error::TooMuchMemory;
    }
    let text = error.to_string();
    let line = text.lines().next().unwrap_or_default().trim();
    let line = line
        .strip_prefix("runtime error: ")
        .or_else(|| line.strip_prefix("syntax error: "))
        .unwrap_or(line);
    Error::Script(line.to_owned())
}
