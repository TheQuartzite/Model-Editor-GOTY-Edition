//! Runs the settings files of old mods.
//!
//! In TPF1 and TPF2 a `.mdl`, `.mtl` or `mod.lua` is a Lua program that returns a
//! table, and plenty of mods use that: they place seats in a loop, or share a bogie
//! between coaches. Reading such a file as text gets only part of it, so it is run,
//! shut in: no files, no programs, no network, no loading of other code, and limits on
//! time and memory. `require` finds the mod's own `res/scripts` and the stand-ins in
//! `builtins.lua`, nothing else.

use std::collections::BTreeMap;
use std::rc::Rc;

use mlua::{HookTriggers, Lua, LuaOptions, MultiValue, StdLib, Table, Value};

use super::value::V;

const MEMORY: usize = 512 << 20;
/// Lua instructions one file may take: a few seconds. The largest models seen need
/// under a hundredth of it.
const STEPS: u64 = 400_000_000;
const STEP: u32 = 100_000;
const DEPTH: usize = 60;

/// Finds one of the mod's own scripts by the name `require` was given.
pub type Finder = Rc<dyn Fn(&str) -> Option<String>>;

pub struct Script {
    lua: Lua,
}

/// The first line of a Lua error, without the internals.
fn plain(e: mlua::Error) -> String {
    let text = match e {
        mlua::Error::CallbackError { cause, .. } => cause.to_string(),
        e => e.to_string(),
    };
    let first = text.lines().next().unwrap_or_default();
    first
        .trim_start_matches("runtime error: ")
        .trim_start_matches("syntax error: ")
        .to_string()
}

impl Script {
    /// `globals` are names that the mod's `strings.lua` sets and other files use.
    /// With `own_names`, a name that isn't set anywhere stands for itself, as in
    /// TPF1's `_(Hopper)`.
    pub fn new(
        find: Finder,
        globals: &BTreeMap<String, V>,
        own_names: bool,
    ) -> Result<Script, String> {
        Self::build(find, globals, own_names).map_err(plain)
    }

    fn build(
        find: Finder,
        globals: &BTreeMap<String, V>,
        own_names: bool,
    ) -> Result<Script, mlua::Error> {
        let lua = Lua::new_with(
            StdLib::TABLE | StdLib::STRING | StdLib::MATH,
            LuaOptions::new(),
        )?;
        lua.set_memory_limit(MEMORY)?;
        let g = lua.globals();
        // The base library can load files and code.
        for name in [
            "load",
            "loadstring",
            "loadfile",
            "dofile",
            "collectgarbage",
            "newproxy",
        ] {
            g.set(name, Value::Nil)?;
        }
        g.get::<Table>("string")?.set("dump", Value::Nil)?;
        g.set("print", lua.create_function(|_, _: MultiValue| Ok(()))?)?;
        let builtins: Table = lua
            .load(include_str!("builtins.lua"))
            .set_name("=builtins")
            .eval()?;
        g.set(
            "_",
            lua.create_function(|lua, text: Value| {
                let t = lua.create_table()?;
                t.raw_set("__text", tostring(&text))?;
                Ok(t)
            })?,
        )?;

        let loaded = lua.create_table()?;
        let (known, done) = (builtins, loaded);
        g.set(
            "require",
            lua.create_function(move |lua, name: String| -> mlua::Result<Value> {
                let had: Value = done.raw_get(name.as_str())?;
                if had != Value::Nil {
                    return Ok(had);
                }
                let got = match find(&name) {
                    Some(src) => {
                        // Stops two scripts that need each other from going round for ever.
                        done.raw_set(name.as_str(), true)?;
                        let v: Value = chunk(lua, &src, &name)?.call(())?;
                        if v == Value::Nil {
                            Value::Boolean(true)
                        } else {
                            v
                        }
                    }
                    None => match known.raw_get(name.as_str())? {
                        Value::Nil => Value::Table(unknown(lua, &name)?),
                        v => v,
                    },
                };
                done.raw_set(name.as_str(), got.clone())?;
                Ok(got)
            })?,
        )?;
        for (k, v) in globals {
            g.set(k.as_str(), to_lua(&lua, v)?)?;
        }
        if own_names {
            let mt = lua.create_table()?;
            mt.set(
                "__index",
                lua.create_function(|_, (_, name): (Value, Value)| Ok(name))?,
            )?;
            g.set_metatable(Some(mt));
        }

        let left = std::sync::Mutex::new(STEPS / STEP as u64);
        lua.set_hook(
            HookTriggers::new().every_nth_instruction(STEP),
            move |_, _| {
                let mut left = left.lock().unwrap_or_else(|e| e.into_inner());
                *left = left.saturating_sub(1);
                if *left == 0 {
                    return Err(mlua::Error::runtime("it takes too long to run"));
                }
                Ok(mlua::VmState::Continue)
            },
        );
        Ok(Script { lua })
    }

    /// Run a file and return what its `data()` gives.
    pub fn data(&self, src: &str, name: &str) -> Result<V, String> {
        self.call_data(src, name)
            .and_then(|v| from_lua(&v, 0))
            .map_err(plain)
    }

    fn call_data(&self, src: &str, name: &str) -> Result<Value, mlua::Error> {
        let returned: Value = chunk(&self.lua, src, name)?.call(())?;
        match self.lua.globals().raw_get("data")? {
            Value::Function(f) => f.call(()),
            _ if returned != Value::Nil => Ok(returned),
            _ => Err(mlua::Error::runtime("it has no data() function")),
        }
    }

    /// The texts and numbers that a file left as globals.
    pub fn globals(&self) -> BTreeMap<String, V> {
        let mut out = BTreeMap::new();
        for (k, v) in self.lua.globals().pairs::<String, Value>().flatten() {
            if let Ok(v @ (V::Str(_) | V::Num(_))) = from_lua(&v, 0) {
                if !k.starts_with('_') {
                    out.insert(k, v);
                }
            }
        }
        out
    }

    pub fn lua(&self) -> &Lua {
        &self.lua
    }

    /// Like [`Script::data`], keeping functions: for sound sets.
    pub fn table(&self, src: &str, name: &str) -> Result<Table, String> {
        match self.call_data(src, name).map_err(plain)? {
            Value::Table(t) => Ok(t),
            _ => Err("data() doesn't return a table".into()),
        }
    }
}

fn chunk(lua: &Lua, src: &str, name: &str) -> mlua::Result<mlua::Function> {
    lua.load(src.trim_start_matches('\u{feff}'))
        .set_name(format!("={name}"))
        // Compiled code could reach past the walls.
        .set_mode(mlua::ChunkMode::Text)
        .into_function()
}

/// One of the old games' scripts that has no stand-in. Naming it is fine; using it
/// stops the file, with a message that says why.
fn unknown(lua: &Lua, module: &str) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    let mt = lua.create_table()?;
    let module = module.to_string();
    mt.set(
        "__index",
        lua.create_function(move |_, (_, key): (Value, Value)| -> mlua::Result<Value> {
            Err(mlua::Error::runtime(format!(
                "it uses the old game's script \"{module}\" ({})",
                tostring(&key)
            )))
        })?,
    )?;
    t.set_metatable(Some(mt));
    Ok(t)
}

fn tostring(v: &Value) -> String {
    match v {
        Value::String(s) => s.to_string_lossy().to_string(),
        Value::Integer(n) => n.to_string(),
        Value::Number(n) => super::value::number(*n),
        Value::Boolean(b) => b.to_string(),
        // `_(_("x"))`
        Value::Table(t) => t.raw_get::<String>("__text").unwrap_or_default(),
        _ => String::new(),
    }
}

fn to_lua(lua: &Lua, v: &V) -> mlua::Result<Value> {
    Ok(match v {
        V::Str(s) => Value::String(lua.create_string(s)?),
        V::Num(n) => Value::Number(*n),
        V::Bool(b) => Value::Boolean(*b),
        _ => Value::Nil,
    })
}

pub fn from_lua(v: &Value, depth: usize) -> mlua::Result<V> {
    if depth > DEPTH {
        return Err(mlua::Error::runtime("its tables are nested without end"));
    }
    Ok(match v {
        Value::Boolean(b) => V::Bool(*b),
        Value::Integer(n) => V::Num(*n as f64),
        Value::Number(n) => V::Num(*n),
        Value::String(s) => V::Str(s.to_string_lossy().to_string()),
        Value::Table(t) => {
            if let Ok(text) = t.raw_get::<String>("__text") {
                return Ok(V::Tr(text));
            }
            let (mut list, mut map) = (Vec::new(), BTreeMap::new());
            for pair in t.pairs::<Value, Value>() {
                let (k, v) = pair?;
                let v = from_lua(&v, depth + 1)?;
                match k {
                    // Functions come out as nothing.
                    _ if v == V::Nil => {}
                    Value::Integer(i) => list.push((i as f64, v)),
                    Value::Number(i) => list.push((i, v)),
                    k => {
                        map.insert(tostring(&k), v);
                    }
                }
            }
            if map.is_empty() {
                list.sort_by(|a, b| a.0.total_cmp(&b.0));
                V::List(list.into_iter().map(|(_, v)| v).collect())
            } else {
                // Entries without a name beside named ones: the games only read the names.
                V::Map(map)
            }
        }
        _ => V::Nil,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(src: &str) -> Result<V, String> {
        run_with(src, &[])
    }

    fn run_with(src: &str, modules: &[(&'static str, &'static str)]) -> Result<V, String> {
        let modules = modules.to_vec();
        let find: Finder = Rc::new(move |n| {
            modules
                .iter()
                .find(|(k, _)| *k == n)
                .map(|(_, s)| s.to_string())
        });
        Script::new(find, &BTreeMap::new(), true)?.data(src, "test")
    }

    #[test]
    fn runs_sums_loops_and_the_mods_own_scripts() {
        let v = run_with(
            "local seats = require 'seats'\nfunction data()\nlocal t = {}\n\
             for i = 1, 3 do t[#t + 1] = seats.at(i) end\n\
             return { c = math.pow(2, 3) / 4, name = _('Coach'), t = t, other = _(Hopper) }\nend",
            &[(
                "seats",
                "local s = {}\nfunction s.at(i) return { x = i * 2 } end\nreturn s",
            )],
        )
        .unwrap();
        assert_eq!(v.get("c"), Some(&V::Num(2.0)));
        assert_eq!(v.get("name"), Some(&V::Tr("Coach".into())));
        assert_eq!(v.get("other"), Some(&V::Tr("Hopper".into())));
        assert_eq!(v.get("t").unwrap().list()[2].get("x"), Some(&V::Num(6.0)));
    }

    #[test]
    fn matrices_turn_the_right_way() {
        let v = run(
            "local transf, vec3 = require 'transf', require 'vec3'\nfunction data()\n\
             return { transf.rotZYXTransl(transf.degToRad(90, 0, 0), vec3.new(1, 2, 3)),\n\
             transf.scaleRotZYXTransl(vec3.new(2, 1, 1), transf.degToRad(0, 0, 90), vec3.new(0, 0, 0)) }\nend",
        )
        .unwrap();
        let round = |v: &V| v.matrix().unwrap().map(|n| n.round() as i32);
        // The first angle is about z: x becomes y.
        assert_eq!(
            round(&v.list()[0]),
            [0, 1, 0, 0, -1, 0, 0, 0, 0, 0, 1, 0, 1, 2, 3, 1]
        );
        // The third about x: y becomes z.
        assert_eq!(
            round(&v.list()[1]),
            [2, 0, 0, 0, 0, 0, 1, 0, 0, -1, 0, 0, 0, 0, 0, 1]
        );
    }

    #[test]
    fn a_file_cant_reach_outside() {
        for name in [
            "io",
            "package",
            "load",
            "dofile",
            "loadstring",
            "python",
            "jit",
            "ffi",
        ] {
            let v = run(&format!(
                "function data() return {{ kind = type({name}) }} end"
            ))
            .unwrap();
            let kind = v.get("kind").unwrap().text().unwrap().to_string();
            // An unknown name is a text here.
            assert!(kind == "nil" || kind == "string", "{name} is a {kind}");
        }
        for f in ["os.execute", "os.remove", "debug.sethook"] {
            assert!(run(&format!("function data() return {{ x = {f}('ls') }} end")).is_err());
        }
        assert!(run("function data() return { x = string.dump(data) } end").is_err());
        assert!(run("\u{1b}Lua").is_err());
    }

    #[test]
    fn endless_and_huge_files_stop() {
        let e = run("function data() while true do end end").unwrap_err();
        assert!(e.contains("too long"), "{e}");
        assert!(run("function data() local s = 'x' while true do s = s .. s end end").is_err());
        assert!(run("function data() local t = {} t.t = t return t end")
            .unwrap_err()
            .contains("without end"));
    }

    #[test]
    fn an_unknown_game_script_is_named_only_when_used() {
        assert!(run("local a = require 'laneutil'\nfunction data() return { a = 1 } end").is_ok());
        let e =
            run("local a = require 'laneutil'\nfunction data() return a.make() end").unwrap_err();
        assert!(e.contains("laneutil") && e.contains("make"), "{e}");
    }
}
