//! Names belong to the editor, including fields whose visible label is in a table header.
use gpui::{Role, base::input::InputAccessibility};

use super::{COUNT, PALETTE, RENAME, ZONE};
use crate::{
    Workspace,
    i18n::{fill, local, tr},
};

fn scoped(field: &str, row: &str) -> String {
    if row.is_empty() {
        return field.into();
    }
    fill(
        local("{field}, {row}", "{field}, {row}", "{row}，{field}"),
        &[("field", field), ("row", row)],
    )
}

impl Workspace {
    pub(super) fn field_label(&self, key: &str, hint: &str) -> String {
        let schedule = self.input_text("set.schedules.name");
        let model = tr("tasks.colModel");
        let name = match key {
            PALETTE => tr("switcher.search"),
            RENAME if matches!(self.renaming, Some(crate::ui::Renaming::Group(_) | crate::ui::Renaming::SkipperGroup(_))) => {
                tr("rename.group")
            }
            RENAME => local("Session name", "Nombre de sesión", "会话名称"),
            crate::menubar::KEYS_SEARCH => tr("keys.search"),
            crate::find::FIELD => tr("section.find"),
            crate::mission::FIELD if !hint.is_empty() => hint,
            crate::mission::FIELD => tr("mission.search"),
            crate::theme_picker::FIELD | "set.appearance.search" => tr("theme.searchAria"),
            crate::prompt::FIELD => {
                return self
                    .prompt
                    .as_ref()
                    .map(|p| p.title.clone())
                    .unwrap_or_else(|| hint.into());
            }
            crate::prompt::HEX => tr("color.hex"),
            crate::workspace::NAME => local(
                "Workspace name",
                "Nombre del espacio de trabajo",
                "工作区名称",
            ),
            crate::workspace::SEARCH => local("Search projects", "Buscar proyectos", "搜索项目"),
            crate::fleet::NAME => tr("fleet.nameLabel"),
            crate::ledger::K_WORKTREE => local("Worktree", "Worktree", "Worktree"),
            "set.files.search" | "set.files.pick" => tr("fixed.images.search"),
            "set.agents.ranks" => tr("settings.names.titles"),
            "set.agents.nouns" => tr("settings.names.names"),
            "set.tasks.new" => tr("table.taskType.newName"),
            "set.schedules.name" => local("Schedule name", "Nombre de la programación", "计划名称"),
            "set.schedules.cron" => {
                return scoped(
                    local("Cron expression", "Expresión cron", "Cron 表达式"),
                    schedule,
                );
            }
            crate::settings::schedules::K_TEXT => return scoped(tr("schedules.task"), schedule),
            COUNT => {
                return scoped(
                    local("Run limit", "Límite de ejecuciones", "运行上限"),
                    schedule,
                );
            }
            "set.hosts.server" => tr("hosts.colServer"),
            "set.hosts.name" => tr("hosts.colName"),
            "set.hosts.user" => tr("hosts.fieldUser"),
            "set.hosts.port" => tr("hosts.fieldPort"),
            "set.skippers.name" => return scoped(tr("workspace.name"), "Admiral"),
            "set.skippers.model" => return scoped(model, "Admiral"),
            "set.skippers.word" => return scoped(tr("workspace.name"), "Skipper"),
            "set.skippers.pmodel" => return scoped(model, "Skipper"),
            ZONE => tr("settings.timeZone"),
            _ => {
                for (prefix, label) in [
                    (
                        "set.agents.name.",
                        local("Agent name", "Nombre del agente", "代理名称"),
                    ),
                    ("set.tasks.type.", tr("schedules.taskType")),
                    ("set.tasks.model.", model),
                    ("set.skippers.m.", model),
                ] {
                    if let Some(row) = key.strip_prefix(prefix) {
                        return scoped(label, row);
                    }
                }
                if let Some(row) = Self::open_command_row(key) {
                    return scoped(tr("settings.open.colWith"), row);
                }
                hint
            }
        };
        name.into()
    }
}

pub(super) fn metadata(
    key: &str,
    label: String,
    hint: &str,
    multiline: bool,
    secret: bool,
) -> InputAccessibility {
    let role = match key {
        PALETTE => Role::EditableComboBox,
        crate::menubar::KEYS_SEARCH
        | crate::find::FIELD
        | crate::mission::FIELD
        | crate::theme_picker::FIELD
        | "set.appearance.search"
        | "set.files.search"
        | "set.files.pick" => Role::SearchInput,
        _ if secret => Role::PasswordInput,
        _ if multiline => Role::MultilineTextInput,
        _ => Role::TextInput,
    };
    // Base transfers expanded state and activation to an editable trigger only
    // when the editor does not supply its own expanded state.
    InputAccessibility::new(Some(role))
        .with_label(Some(label.into()))
        .with_value_exposed(!secret)
        .with_placeholder((!hint.is_empty()).then(|| hint.to_owned().into()))
        .with_expanded((key == PALETTE).then_some(true))
}
