use anyhow::Result;
use super::persistence::edit_table;

/// Writes `[agents] enabled = [...]`, keeping the rest of the file.
pub fn set_enabled_agents(enabled: &[String]) -> Result<()> {
    let mut list = toml_edit::Array::new();
    for a in enabled {
        list.push(a.as_str());
    }
    edit_agents(|t| {
        t["enabled"] = toml_edit::value(list);
        Ok(())
    })
}

/// Sets `[agents.commands] <id> = "<command>"`. An empty command removes the
/// override, so the default applies again. An id Skiff does not know is a
/// custom agent: setting it adds the agent, and an empty command removes it.
/// Setting a removed default brings it back.
pub fn set_agent_command(id: &str, command: &str) -> Result<()> {
    let id = agent_name(id)?;
    let command = command.trim();
    edit_agents(|t| {
        if command.is_empty() {
            commands(t)?.remove(id);
            if !is_known(id) {
                enabled_list(t, |l| l.retain(|v| v.as_str() != Some(id)));
            }
            return Ok(());
        }
        let new = !is_known(id) && !commands(t)?.contains_key(id);
        commands(t)?[id] = toml_edit::value(command);
        unremove(t, id);
        // A new agent starts on.
        if new {
            enabled_list(t, |l| l.push(id));
        }
        Ok(())
    })
}

/// Hold the lock through the in-use check and removal. The daemon's PATH
/// determines whether the switch is available, even if the app's PATH differs.
pub fn remove_agent_checked(expected: &crate::project::AgentInfo) -> Result<()> {
    let _lock = super::persistence::edit_lock()?;
    let cfg = super::load()?.agents;
    let rows = crate::project::agents_in(&cfg, |_, _| Some(expected.installed));
    anyhow::ensure!(
        rows.iter().any(|a| a.id == expected.id && a.command == expected.command && a.enabled == expected.enabled),
        "Agent {} changed. Reopen Agents.", expected.id
    );
    remove_agent(&expected.id)
}

/// Takes an agent out of the list. A default goes to `[agents] removed`, so
/// `restore_agents` can bring it back. An agent that something starts
/// ([`crate::project::used_by`]) is refused.
pub fn remove_agent(id: &str) -> Result<()> {
    // Something starts it: it stays, and the line says what.
    if let Some(line) = crate::project::used_by(&super::load()?, id.trim()) {
        anyhow::bail!("{line}. {} stays.", id.trim());
    }
    edit_agents(|t| {
        drop_agent(t, id)?;
        Ok(())
    })
}

/// Gives an agent a new name. It keeps its command and its switch.
pub fn rename_agent(id: &str, name: &str) -> Result<()> {
    let name = agent_name(name)?;
    if name == id {
        return Ok(());
    }
    let list = crate::project::agents();
    let Some(cur) = list.iter().find(|a| a.id == id) else {
        anyhow::bail!("no agent named {id}");
    };
    if list.iter().any(|a| a.id == name) {
        anyhow::bail!("an agent named {name} exists");
    }
    let command = cur.command.clone();
    edit_agents(|t| {
        let was_on = drop_agent(t, id)?;
        commands(t)?[name] = toml_edit::value(command.as_str());
        unremove(t, name);
        if was_on {
            enabled_list(t, |l| l.push(name));
        }
        Ok(())
    })?;
    // Task types and Skipper rows that start the agent follow it to its new name.
    let a = super::load()?.skiff_agent;
    if a.tasks.0.iter().any(|(_, r)| r.agent == id) || a.skippers.values().any(|r| r.agent == id) {
        edit_table("skiff_agent", |t| {
            for key in ["tasks", "skippers"] {
                let Some(rows) = t.get_mut(key).and_then(|v| v.as_table_mut()) else { continue };
                for (_, row) in rows.iter_mut() {
                    if let Some(r) = row.as_value_mut().and_then(|v| v.as_inline_table_mut()) {
                        if r.get("agent").and_then(|v| v.as_str()) == Some(id) {
                            r.insert("agent", name.into());
                        }
                    }
                }
            }
            Ok(())
        })?;
    }
    Ok(())
}

/// Brings back every removed default.
pub fn restore_agents() -> Result<()> {
    edit_agents(|t| {
        t.remove("removed");
        Ok(())
    })
}

fn agent_name(id: &str) -> Result<&str> {
    let id = id.trim();
    if id.is_empty() {
        anyhow::bail!("an agent needs a name");
    }
    Ok(id)
}

fn is_known(id: &str) -> bool {
    crate::project::KNOWN_AGENTS.iter().any(|&(k, _)| k == id)
}

/// Removes the agent's command and switch. True when the enabled list had it.
fn drop_agent(t: &mut toml_edit::Table, id: &str) -> Result<bool> {
    commands(t)?.remove(id);
    let mut was_on = false;
    enabled_list(t, |l| {
        was_on = l.iter().any(|v| v.as_str() == Some(id));
        l.retain(|v| v.as_str() != Some(id));
    });
    if is_known(id) {
        let removed = t
            .entry("removed")
            .or_insert_with(|| toml_edit::value(toml_edit::Array::new()))
            .as_array_mut()
            .ok_or_else(|| anyhow::anyhow!("`agents.removed` is not a list"))?;
        if !removed.iter().any(|v| v.as_str() == Some(id)) {
            removed.push(id);
        }
    }
    Ok(was_on)
}

fn unremove(t: &mut toml_edit::Table, id: &str) {
    if let Some(l) = t.get_mut("removed").and_then(|e| e.as_array_mut()) {
        l.retain(|v| v.as_str() != Some(id));
    }
}

/// Edits `[agents] enabled` when it is set. Absent means every installed agent.
fn enabled_list(t: &mut toml_edit::Table, f: impl FnOnce(&mut toml_edit::Array)) {
    if let Some(l) = t.get_mut("enabled").and_then(|e| e.as_array_mut()) {
        f(l);
    }
}

fn commands(t: &mut toml_edit::Table) -> Result<&mut toml_edit::Table> {
    t.entry("commands")
        .or_insert_with(|| {
            let mut c = toml_edit::Table::new();
            c.set_implicit(false);
            toml_edit::Item::Table(c)
        })
        .as_table_mut()
        .ok_or_else(|| anyhow::anyhow!("`agents.commands` is not a table"))
}

/// Sets or removes `icon` on the named project. `None` removes the key, so
/// Sets `[appearance] theme`, or removes it for the default.
pub fn set_app_theme(theme: Option<&str>) -> Result<()> {
    super::client::edit_table("appearance", |t| {
        match theme {
            Some(v) => t["theme"] = toml_edit::value(v),
            None => {
                t.remove("theme");
            }
        }
        Ok(())
    })
}

/// Sets `[appearance] font_size`, or removes it for the default.
pub fn set_font_size(size: Option<u8>) -> Result<()> {
    super::client::edit_table("appearance", |t| {
        match size {
            Some(v) => t["font_size"] = toml_edit::value(i64::from(v)),
            None => {
                t.remove("font_size");
            }
        }
        Ok(())
    })
}

/// Sets `[appearance] mission_view` to `crew` or `recorder`: the view
/// Mission control opens on. An absent key means `crew`.
pub fn set_mission_view(view: &str) -> Result<()> {
    if view != "crew" && view != "recorder" {
        anyhow::bail!("unknown Mission control view: {view}");
    }
    super::client::edit_table("appearance", |t| {
        t["mission_view"] = toml_edit::value(view);
        Ok(())
    })
}

/// Sets `[appearance] language` to a code such as `es`, or removes it for
/// the system language. It goes in client.toml, as the other appearance keys.
pub fn set_language(language: Option<&str>) -> Result<()> {
    if let Some(v) = language.filter(|v| v.is_empty() || !v.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')) {
        anyhow::bail!("not a language code: {v}");
    }
    super::client::edit_table("appearance", |t| {
        match language {
            Some(v) => t["language"] = toml_edit::value(v),
            None => {
                t.remove("language");
            }
        }
        Ok(())
    })
}

/// Sets `[appearance] time_zone` to an IANA name such as `Europe/Madrid`,
/// or removes it for the system's zone.
pub fn set_time_zone(zone: Option<&str>) -> Result<()> {
    if let Some(v) = zone.filter(|v| v.is_empty() || !v.chars().all(|c| c.is_ascii_alphanumeric() || "/_+-".contains(c))) {
        anyhow::bail!("not a time zone: {v}");
    }
    super::client::edit_table("appearance", |t| {
        match zone {
            Some(v) => t["time_zone"] = toml_edit::value(v),
            None => {
                t.remove("time_zone");
            }
        }
        Ok(())
    })
}

/// The values `[appearance] clock` takes.
pub const CLOCKS: [&str; 2] = ["24", "12"];

/// Sets `[appearance] clock` to `24` or `12`, or removes it for the clock
/// of the app language.
pub fn set_clock(clock: Option<&str>) -> Result<()> {
    if let Some(v) = clock.filter(|v| !CLOCKS.contains(v)) {
        anyhow::bail!("unknown clock: {v}");
    }
    super::client::edit_table("appearance", |t| {
        match clock {
            Some(v) => t["clock"] = toml_edit::value(v),
            None => {
                t.remove("clock");
            }
        }
        Ok(())
    })
}

/// Sets `[appearance] glass`: how clear the app's glass is, 0 (off) to 100.
pub fn set_glass(percent: u8) -> Result<()> {
    if percent > 100 {
        anyhow::bail!("glass must be 0 to 100: {percent}");
    }
    super::client::edit_table("appearance", |t| {
        t["glass"] = toml_edit::value(i64::from(percent));
        Ok(())
    })
}

/// The values `[appearance] menu_layout` takes.
pub const MENU_LAYOUTS: [&str; 2] = ["header-bar", "menu-bar"];

/// Sets `[appearance] menu_layout`, or removes it for the automatic choice.
pub fn set_menu_layout(layout: Option<&str>) -> Result<()> {
    if let Some(v) = layout.filter(|v| !MENU_LAYOUTS.contains(v)) {
        anyhow::bail!("unknown menu layout: {v}");
    }
    super::client::edit_table("appearance", |t| {
        match layout {
            Some(v) => t["menu_layout"] = toml_edit::value(v),
            None => {
                t.remove("menu_layout");
            }
        }
        Ok(())
    })
}

/// The keys `[open]` takes.
pub const OPEN_KEYS: [&str; 5] = ["diff", "text", "markdown", "html", "image"];

/// Whether this `[open]` key has a peek setting. Where a diff or an image
/// opens does not follow `peek`.
pub fn open_has_peek_setting(key: &str) -> bool {
    OPEN_KEYS.contains(&key) && key != "diff" && key != "image"
}

/// Sets whether selecting this file kind opens its command in the peek.
pub fn set_open_peek(key: &str, peek: bool) -> Result<()> {
    if !open_has_peek_setting(key) {
        anyhow::bail!("unknown file kind: {key}");
    }
    super::client::edit_table("open", |t| {
        let mut kinds = t.get("peek").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        kinds.retain(|v| v.as_str() != Some(key));
        if peek { kinds.push(key); }
        t["peek"] = toml_edit::value(kinds);
        // A program's own `opens` wins over the list, so it follows too.
        if let Some(row) = t.get_mut("commands").and_then(|c| c.as_table_like_mut()).and_then(|c| c.get_mut(key)).and_then(|r| r.as_table_like_mut()) {
            if row.contains_key("opens") {
                row.insert("opens", toml_edit::value(if peek { "peek" } else { "app" }));
            }
        }
        Ok(())
    })
}

/// Sets one `[open]` command, or removes it for the default.
pub fn set_open(key: &str, command: Option<&str>) -> Result<()> {
    if !OPEN_KEYS.contains(&key) {
        anyhow::bail!("unknown [open] key: {key}");
    }
    super::client::edit_table("open", |t| write_open(t, key, command))
}

/// Writes one `[open]` command line, or removes it. It replaces the key's
/// program: a key has one setting.
fn write_open(t: &mut toml_edit::Table, key: &str, command: Option<&str>) -> Result<()> {
    match command {
        Some(v) => t[key] = toml_edit::value(v),
        None => {
            t.remove(key);
        }
    }
    drop_open_command(t, key);
    Ok(())
}

/// Sets one `[open.commands.<key>]` program, which Skiff runs with no
/// shell, or removes it. It replaces the key's command line.
pub fn set_open_command(key: &str, command: Option<&super::OpenCommand>) -> Result<()> {
    if !OPEN_KEYS.contains(&key) {
        anyhow::bail!("unknown [open] key: {key}");
    }
    if let Some(c) = command {
        if c.program.trim().is_empty() {
            anyhow::bail!("the program is empty");
        }
        if c.opens.as_deref().is_some_and(|o| o != "peek" && o != "app") {
            anyhow::bail!("opens is peek or app");
        }
    }
    super::client::edit_table("open", |t| write_open_command(t, key, command))
}

/// Writes `[open.commands.<key>]` into the `[open]` table, or removes it.
fn write_open_command(t: &mut toml_edit::Table, key: &str, command: Option<&super::OpenCommand>) -> Result<()> {
    let Some(c) = command else {
        drop_open_command(t, key);
        return Ok(());
    };
    t.remove(key);
    let mut row = toml_edit::Table::new();
    row["program"] = toml_edit::value(c.program.trim());
    row["args"] = toml_edit::value(c.args.iter().map(String::as_str).collect::<toml_edit::Array>());
    if let Some(opens) = &c.opens {
        row["opens"] = toml_edit::value(opens.as_str());
    }
    if !c.git_args.is_empty() {
        row["git_args"] = toml_edit::value(c.git_args.iter().map(String::as_str).collect::<toml_edit::Array>());
    }
    let commands = t.entry("commands").or_insert_with(|| {
        let mut table = toml_edit::Table::new();
        table.set_implicit(true);
        toml_edit::Item::Table(table)
    });
    let Some(commands) = commands.as_table_mut() else {
        anyhow::bail!("[open] commands is not a table");
    };
    commands[key] = toml_edit::Item::Table(row);
    Ok(())
}

fn drop_open_command(t: &mut toml_edit::Table, key: &str) {
    let empty = match t.get_mut("commands").and_then(|c| c.as_table_like_mut()) {
        Some(commands) => {
            commands.remove(key);
            commands.is_empty()
        }
        None => false,
    };
    if empty {
        t.remove("commands");
    }
}

/// One `[skiff_agent]` key. `None` removes it, so its default applies.
pub enum SkiffAgentKey<'a> {
    Name(Option<&'a str>),
    SkipperName(Option<&'a str>),
    Agent(Option<&'a str>),
    /// One word, as a task type's model.
    Model(Option<&'a str>),
    Folder(Option<&'a std::path::Path>),
    ContinueOnRestore(bool),
    ProjectAgent(Option<&'a str>),
    ProjectModel(Option<&'a str>),
    /// Auto flush's age in days. `0`: off.
    CacheDays(u32),
    /// The size limit, in MB, of one file the cache copies.
    CacheMaxMb(u32),
    /// The ledger's auto prune age in days. `0`: keep all.
    LedgerDays(u32),
    /// The Skippers list's order, by scope. Empty: tree order.
    SkippersOrder(&'a [String]),
}

/// Sets one `[skiff_agent]` key, keeping the rest of the file. The folder is
/// written as the absolute path it is given.
pub fn set_skiff_agent(key: SkiffAgentKey) -> Result<()> {
    let text = |v: Option<&str>| v.map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned);
    let model = |v: Option<&str>| crate::tasks::check_model(v).map(|m| m.map(toml_edit::value));
    let model = match &key {
        SkiffAgentKey::Model(v) | SkiffAgentKey::ProjectModel(v) => model(*v)?,
        _ => None,
    };
    edit_table("skiff_agent", |t| {
        let (k, v) = match key {
            SkiffAgentKey::Name(v) => ("name", text(v).map(toml_edit::value)),
            SkiffAgentKey::SkipperName(v) => ("skipper_name", text(v).map(toml_edit::value)),
            SkiffAgentKey::Agent(v) => ("agent", text(v).map(toml_edit::value)),
            // The full path, never `~` or a relative one: the folder is the same wherever Skiff starts.
            SkiffAgentKey::Folder(v) => ("folder", v.map(|p| toml_edit::value(p.to_string_lossy().into_owned()))),
            SkiffAgentKey::Model(_) => ("model", model),
            // Off is the default: the key goes.
            SkiffAgentKey::ContinueOnRestore(on) => ("continue_on_restore", on.then(|| toml_edit::value(true))),
            // None: the Skipper's own agent.
            SkiffAgentKey::ProjectAgent(v) => ("project_agent", text(v).map(toml_edit::value)),
            SkiffAgentKey::ProjectModel(_) => ("project_model", model),
            // The default: the key goes.
            SkiffAgentKey::CacheDays(n) => ("cache_days", (n != crate::config::CACHE_DAYS).then(|| toml_edit::value(i64::from(n)))),
            SkiffAgentKey::CacheMaxMb(n) => ("cache_max_mb", (n != 0 && n != crate::config::CACHE_MAX_MB).then(|| toml_edit::value(i64::from(n)))),
            // Keep all is the default: the key goes.
            SkiffAgentKey::LedgerDays(n) => ("ledger_days", (n != 0).then(|| toml_edit::value(i64::from(n)))),
            SkiffAgentKey::SkippersOrder(names) => {
                let mut list = toml_edit::Array::new();
                let mut seen = std::collections::HashSet::new();
                for name in names.iter().map(|n| n.trim()).filter(|n| !n.is_empty()) {
                    if seen.insert(name) {
                        list.push(name);
                    }
                }
                ("skippers_order", (!list.is_empty()).then(|| toml_edit::value(list)))
            }
        };
        match v {
            Some(v) => t[k] = v,
            None => {
                t.remove(k);
            }
        }
        Ok(())
    })
}

/// Sets `[sessions] log_days`, the session log's age limit in days. `0`
/// keeps every row. The default removes the key.
pub fn set_log_days(days: u32) -> Result<()> {
    edit_table("sessions", |t| write_log_days(t, days))
}

fn write_log_days(t: &mut toml_edit::Table, days: u32) -> Result<()> {
    match days {
        crate::config::LOG_DAYS => {
            t.remove("log_days");
        }
        n => t["log_days"] = toml_edit::value(i64::from(n)),
    }
    Ok(())
}

/// Adds `[skiff_agent.tasks] <name> = { agent, model }` at the end of the
/// table. Refuses a name that is there.
pub fn add_task_type(name: &str, agent: &str, model: Option<&str>) -> Result<()> {
    let name = crate::tasks::check_name(name)?;
    let row = task_row(agent, model)?;
    edit_table("skiff_agent", |t| {
        let tasks = tasks(t)?;
        if tasks.contains_key(name) {
            anyhow::bail!("A task type named {name} exists. Change it in its row.");
        }
        tasks.insert(name, toml_edit::value(row));
        Ok(())
    })
}

/// Changes the agent and model of a task type, in its place. An empty model
/// takes the key out: the agent's default. An agent that takes its model in
/// its command saves no model.
pub fn set_task_type(name: &str, agent: &str, model: Option<&str>) -> Result<()> {
    let row = task_row(agent, model)?;
    edit_table("skiff_agent", |t| {
        let tasks = tasks(t)?;
        if !tasks.contains_key(name) {
            anyhow::bail!("There is no task type {name}.");
        }
        tasks.insert(name, toml_edit::value(row));
        Ok(())
    })
}

/// Gives a task type a new name. It keeps its place, its agent and its model.
pub fn rename_task_type(name: &str, to: &str) -> Result<()> {
    let to = crate::tasks::check_name(to)?;
    if to == name {
        return Ok(());
    }
    edit_table("skiff_agent", |t| {
        let tasks = tasks(t)?;
        if !tasks.contains_key(name) {
            anyhow::bail!("There is no task type {name}.");
        }
        if tasks.contains_key(to) {
            anyhow::bail!("A task type named {to} exists. {name} keeps its name.");
        }
        // Take every row out and put them back in order, with the new name.
        let keys: Vec<String> = tasks.iter().map(|(k, _)| k.to_string()).collect();
        let rows: Vec<(String, toml_edit::Item)> = keys.into_iter().filter_map(|k| tasks.remove(&k).map(|v| (k, v))).collect();
        for (k, v) in rows {
            tasks.insert(if k == name { to } else { &k }, v);
        }
        Ok(())
    })
}

/// Hold the edit lock across the comparison and the nested table edit.
/// A task preview can omit a saved model, so compare the original row.
pub fn remove_task_type_checked(name: &str, expected: &super::TaskRow) -> Result<()> {
    let _lock = super::persistence::edit_lock()?;
    anyhow::ensure!(
        super::load()?.skiff_agent.tasks.get(name) == Some(expected),
        "Task type {name} changed. Reopen Task types."
    );
    remove_task_type(name)
}

/// Takes a task type out. The last one takes the table out too.
pub fn remove_task_type(name: &str) -> Result<()> {
    edit_table("skiff_agent", |t| {
        tasks(t)?.remove(name);
        if t.get("tasks").and_then(|v| v.as_table()).is_some_and(|v| v.is_empty()) {
            t.remove("tasks");
        }
        Ok(())
    })
}

/// Sets one project or fleet Skipper's own agent and model in
/// `[skiff_agent.skippers]`, by scope: a project's name or `fleet:<name>`.
/// `None` takes the row out, so the Skipper starts `project_agent` again.
pub fn set_skipper_agent(scope: &str, agent: Option<&str>, model: Option<&str>) -> Result<()> {
    let scope = scope.trim();
    if scope.is_empty() || scope == "fleet:" {
        anyhow::bail!("a Skipper row needs a project or fleet");
    }
    let row = agent.map(str::trim).filter(|a| !a.is_empty()).map(|a| task_row(a, model)).transpose()?;
    edit_table("skiff_agent", |t| {
        match row {
            Some(row) => {
                table(t, "skippers")?.insert(scope, toml_edit::value(row));
            }
            None => {
                if let Some(rows) = t.get_mut("skippers").and_then(|v| v.as_table_mut()) {
                    rows.remove(scope);
                }
            }
        }
        drop_empty(t, "skippers");
        Ok(())
    })
}

/// Moves a Skipper's row in `[skiff_agent.skippers]` from scope `from` to
/// `to`, as Rename fleet… moves `fleet:<old>`. No row: nothing changes.
pub fn rename_skipper_scope(from: &str, to: &str) -> Result<()> {
    if !super::load()?.skiff_agent.skippers.contains_key(from) {
        return Ok(());
    }
    edit_table("skiff_agent", |t| {
        let rows = table(t, "skippers")?;
        if let Some(row) = rows.remove(from) {
            rows.insert(to, row);
        }
        Ok(())
    })
}

/// `{ agent = "claude", model = "opus" }` for an agent Skiff lists.
fn task_row(agent: &str, model: Option<&str>) -> Result<toml_edit::InlineTable> {
    let agent = agent.trim();
    let Some(a) = crate::project::agents().into_iter().find(|a| a.id == agent) else {
        anyhow::bail!("There is no agent {agent}. Add it in Settings › Agents.");
    };
    // An agent that takes its model in its command saves none, whatever came with it.
    let takes_model = !a.custom && crate::tasks::model_flag(&a.id).is_some();
    let model = if takes_model { crate::tasks::check_model(model)? } else { None };
    let mut row = toml_edit::InlineTable::new();
    row.insert("agent", agent.into());
    if let Some(m) = model {
        row.insert("model", m.into());
    }
    Ok(row)
}

/// `[skiff_agent.tasks]`, made on first use.
fn tasks(t: &mut toml_edit::Table) -> Result<&mut toml_edit::Table> {
    table(t, "tasks")
}

/// `[skiff_agent.<key>]`, made on first use.
fn table<'a>(t: &'a mut toml_edit::Table, key: &str) -> Result<&'a mut toml_edit::Table> {
    t.entry(key)
        .or_insert_with(|| {
            let mut c = toml_edit::Table::new();
            c.set_implicit(false);
            toml_edit::Item::Table(c)
        })
        .as_table_mut()
        .ok_or_else(|| anyhow::anyhow!("`skiff_agent.{key}` is not a table"))
}

/// Takes `[skiff_agent.<key>]` out when it has no rows.
fn drop_empty(t: &mut toml_edit::Table, key: &str) {
    if t.get(key).and_then(|v| v.as_table()).is_some_and(|v| v.is_empty()) {
        t.remove(key);
    }
}

fn edit_agents(f: impl FnOnce(&mut toml_edit::Table) -> Result<()>) -> Result<()> {
    edit_table("agents", f)
}

#[cfg(test)]
mod log_days_tests {
    /// #306: `[sessions] log_days` reads 30 when absent and 0 as keep all,
    /// and the default writes no key.
    #[test]
    fn settings_log_days_round_trip() {
        let read = |text: &str| crate::config::parse(text).unwrap().sessions.log_days();
        assert_eq!(read(""), 30);
        assert_eq!(read("[sessions]\nlog_days = 0\n"), 0);
        assert_eq!(read("[sessions]\nlog_days = 90\n"), 90);
        let dir = std::env::temp_dir().join(format!("skiff-log-days-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("projects.toml");
        let set = |days: u32| {
            super::super::persistence::edit_table_in(&file, "sessions", |t| super::write_log_days(t, days)).unwrap();
            crate::config::load_from(&file).unwrap().sessions.log_days()
        };
        assert_eq!(set(7), 7);
        assert_eq!(set(0), 0);
        assert_eq!(set(30), 30);
        assert!(!std::fs::read_to_string(&file).unwrap().contains("log_days"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
mod open_command_tests {
    use super::*;
    use crate::config::OpenCommand;

    /// #303: a custom command from Settings › Open with is in the file after
    /// a restart, with its words and place; a reset takes it out.
    #[test]
    fn a_custom_open_command_round_trips_through_the_config_file() {
        let dir = std::env::temp_dir().join(format!("skiff-open-cmd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (projects, client) = (dir.join("projects.toml"), dir.join("client.toml"));
        std::fs::write(&client, "schema = 2\n\n[open]\ntext = \"code\"\npeek = [\"text\"]\n").unwrap();
        let diff = OpenCommand { program: "difft".into(), args: vec!["--color=always".into(), "{target}".into()], opens: None, git_args: vec![] };
        let text = OpenCommand { program: "/opt/my tools/ed".into(), args: vec!["-n".into(), "{path}".into(), "it's".into()], opens: Some("app".into()), git_args: vec![] };
        super::super::persistence::edit_table_in(&client, "open", |t| write_open_command(t, "diff", Some(&diff))).unwrap();
        super::super::persistence::edit_table_in(&client, "open", |t| write_open_command(t, "text", Some(&text))).unwrap();
        let open = super::super::client::load_from(&projects, &client).unwrap().open;
        assert_eq!(open.commands.get("diff"), Some(&diff));
        assert_eq!(open.commands.get("text"), Some(&text));
        assert_eq!(open.text, None, "the program replaces the command line");
        assert!(!crate::open::in_peek(&open, "text"), "its opens wins over the peek list");
        super::super::persistence::edit_table_in(&client, "open", |t| write_open_command(t, "diff", None)).unwrap();
        let open = super::super::client::load_from(&projects, &client).unwrap().open;
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(open.commands.get("diff"), None);
        assert_eq!(open.commands.get("text"), Some(&text));
        assert_eq!(text.line("{path}"), "'/opt/my tools/ed' -n {path} 'it'\\''s'");
    }

    /// #303: an older Skiff left a preset line beside a program for one
    /// key. It reads as the program alone; a preset or Default then
    /// replaces both, and a program replaces both too.
    #[test]
    fn a_key_has_one_setting() {
        let file = "[open]\ndiff = \"git -c core.pager=delta diff {target}\"\ntext = \"micro\"\n\n[open.commands.diff]\nprogram = \"delta\"\nargs = [\"--side-by-sude\"]\ninput = \"patch\"\n";
        let open: crate::config::Open = toml::from_str::<toml::Table>(file).unwrap()["open"].clone().try_into().unwrap();
        assert_eq!(open.diff, None, "the program is the one setting");
        assert_eq!(open.commands["diff"].args, ["--side-by-sude"]);
        assert_eq!(open.text.as_deref(), Some("micro"));
        let mut doc: toml_edit::DocumentMut = file.parse().unwrap();
        let t = doc["open"].as_table_mut().unwrap();
        write_open(t, "diff", Some("git -c core.pager=delta diff {target}")).unwrap();
        assert!(t.get("commands").is_none(), "a preset clears the program: {doc}");
        let mut doc: toml_edit::DocumentMut = file.parse().unwrap();
        let t = doc["open"].as_table_mut().unwrap();
        write_open(t, "diff", None).unwrap();
        assert!(t.get("diff").is_none() && t.get("commands").is_none(), "Default clears both: {doc}");
        let mut doc: toml_edit::DocumentMut = file.parse().unwrap();
        let t = doc["open"].as_table_mut().unwrap();
        write_open_command(t, "diff", Some(&OpenCommand { program: "delta".into(), args: vec![], opens: None, git_args: vec![] })).unwrap();
        assert!(t.get("diff").is_none() && t.get("text").is_some(), "a program clears the line: {doc}");
    }

    /// An `input` from an older Skiff reads as the words it stood for, and
    /// the next save leaves it out.
    #[test]
    fn an_old_input_reads_as_its_words() {
        let read = |row: &str| toml::from_str::<OpenCommand>(row).unwrap();
        let target = read("program = \"difft\"\nargs = [\"--color=always\"]\ninput = \"target\"\n");
        assert_eq!(target.args, ["--color=always", "{target}"]);
        assert!(target.takes_target());
        assert_eq!(read("program = \"difft\"\nargs = [\"{target}\", \"-x\"]\ninput = \"target\"\n").args, ["{target}", "-x"]);
        assert!(!read("program = \"delta\"\ninput = \"patch\"\n").takes_target());
        let mut t = toml_edit::Table::new();
        write_open_command(&mut t, "diff", Some(&target)).unwrap();
        assert!(!t.to_string().contains("input"), "{t}");
    }
}
