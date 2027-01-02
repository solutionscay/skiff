//! Use the desktop catalogs directly. The running app keeps the language it
//! opened with. Settings can save a different choice for the next start.
use skiff_core::session::SessionState;
use std::{
    collections::HashMap,
    sync::{LazyLock, OnceLock},
};

type Catalog = HashMap<&'static str, String>;

// Each message in desktop/src/i18n is one JSON string pair on its own line.
// Decode the values with serde so quotes, newlines and Unicode survive.
fn catalog(source: &'static str) -> Catalog {
    source
        .lines()
        .filter_map(|line| {
            let (key, value) = line.trim().strip_prefix('"')?.split_once("\":")?;
            let mut words: String =
                serde_json::from_str(value.trim().trim_end_matches(',')).ok()?;
            // The desktop catalogs name the Tauri app in these commands.
            if matches!(key, "cmd.about" | "about.title" | "cmd.quitMac" | "key.quit") {
                let name = if words.contains("Skiff Classic") {
                    "Skiff Classic"
                } else {
                    "Skiff"
                };
                words = words.replace(name, app_name());
            }
            if cfg!(target_os = "macos") && key == "select.one" {
                words = words.replace("Ctrl+", "⌘+");
            }
            Some((key, words))
        })
        .collect()
}

static EN: LazyLock<Catalog> =
    LazyLock::new(|| catalog(include_str!("../../desktop/src/i18n/en.ts")));
static ES: LazyLock<Catalog> =
    LazyLock::new(|| catalog(include_str!("../../desktop/src/i18n/es.ts")));
static ZH: LazyLock<Catalog> =
    LazyLock::new(|| catalog(include_str!("../../desktop/src/i18n/zh.ts")));

pub const LANGUAGES: [&str; 3] = ["en", "es", "zh"];

fn messages(code: &str) -> &'static Catalog {
    match code {
        "es" => &ES,
        "zh" => &ZH,
        _ => &EN,
    }
}

/// Same script and region rules as desktop's catalogFor.
pub fn catalog_for(locale: &str) -> &'static str {
    let locale = locale.to_ascii_lowercase();
    let mut parts = locale.split(['-', '_']);
    match parts.next() {
        Some("es") => "es",
        Some("zh") => {
            let hans = parts.clone().any(|p| p == "hans");
            if !hans && parts.any(|p| matches!(p, "hant" | "tw" | "hk" | "mo")) {
                "en"
            } else {
                "zh"
            }
        }
        _ => "en",
    }
}

static SYSTEM: LazyLock<String> = LazyLock::new(|| sys_locale::get_locale().unwrap_or_default());
static CURRENT: OnceLock<&'static str> = OnceLock::new();

pub fn system() -> &'static str {
    catalog_for(&SYSTEM)
}

pub fn init(saved: Option<&str>) {
    CURRENT.get_or_init(|| saved.map_or_else(system, catalog_for));
}

pub fn current() -> &'static str {
    CURRENT.get().copied().unwrap_or("en")
}

/// The default hour cycle of each catalog, with common regional overrides.
pub fn hour12() -> bool {
    let lang = current();
    if lang == system() {
        let region = SYSTEM.split(['-', '_']).skip(1).find(|s| s.len() == 2);
        match region {
            Some("GB" | "IE" | "ZA") => return false,
            Some("US" | "CO" | "DO" | "PR" | "VE" | "PA" | "SV" | "HN" | "NI" | "PH") => {
                return true;
            }
            _ => {}
        }
    }
    lang == "en"
}

fn lookup(code: &str, key: &str) -> Option<&'static str> {
    messages(code)
        .get(key)
        .or_else(|| EN.get(key))
        .map(String::as_str)
}

pub fn name(code: &str) -> &'static str {
    lookup(code, "language.name").expect("English catalog has language.name")
}

// The signed test bundle can use the same daemon as an installed app.
#[cfg(target_os = "macos")]
static TEST_BUNDLE: LazyLock<bool> = LazyLock::new(crate::macos_update::is_test_bundle);

pub fn app_name() -> &'static str {
    #[cfg(target_os = "macos")]
    if *TEST_BUNDLE {
        return "Skiff Test";
    }
    "Skiff"
}

pub fn tr(key: &'static str) -> &'static str {
    if key.starts_with("gpui.") {
        return gpui_message(key).unwrap_or(key);
    }
    lookup(current(), key).unwrap_or(key)
}

/// Substitute once, leaving braces inside the supplied values alone.
pub fn fill(text: &str, vars: &[(&str, &str)]) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, tail)) = rest.split_once('{') {
        let Some((name, after)) = tail.split_once('}') else {
            break;
        };
        out.push_str(before);
        if let Some((_, value)) = vars.iter().find(|(key, _)| *key == name) {
            out.push_str(value);
        } else {
            out.push_str(&rest[before.len()..rest.len() - after.len()]);
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

pub fn plural(key: &str, count: u64) -> &str {
    let form = if count == 1 && current() != "zh" {
        "one"
    } else {
        "other"
    };
    lookup(current(), &format!("{key}#{form}"))
        .or_else(|| lookup(current(), &format!("{key}#other")))
        .unwrap_or(key)
}

pub fn tn(key: &str, count: usize, vars: &[(&str, &str)]) -> String {
    let text = plural(key, count as u64);
    let count = count.to_string();
    let mut values = vec![("count", count.as_str())];
    values.extend_from_slice(vars);
    fill(text, &values)
}

/// Fill a single named field without interpreting braces in its value.
pub fn arg(key: &'static str, field: &str, value: impl std::fmt::Display) -> String {
    fill(tr(key), &[(field, &value.to_string())])
}

/// GPUI labels and date words without a desktop message.
pub fn local(en: &'static str, es: &'static str, zh: &'static str) -> &'static str {
    match current() {
        "es" => es,
        "zh" => zh,
        _ => en,
    }
}

pub fn watching_count(count: usize) -> String {
    let text = local("Watching {count}", "Vigilando {count}", "监视 {count} 项");
    fill(text, &[("count", &count.to_string())])
}

pub fn delivery_delayed() -> &'static str {
    local("Delivery delayed", "Entrega pendiente", "投递延迟")
}

pub fn watching_word() -> &'static str {
    local("Watching", "Vigilando", "监视中")
}

pub fn state_word(state: SessionState) -> &'static str {
    match state {
        SessionState::Working => tr("state.working"),
        SessionState::Waiting => tr("state.waiting"),
        SessionState::Done => tr("state.done"),
        SessionState::Idle => tr("state.idle"),
    }
}

pub fn clock12(hour: i32, minute: i32) -> String {
    let h = if hour % 12 == 0 { 12 } else { hour % 12 };
    let period = if hour < 12 { local("AM", "a. m.", "上午") } else { local("PM", "p. m.", "下午") };
    if current() == "zh" {
        format!("{period}{h}:{minute:02}")
    } else {
        format!("{h}:{minute:02} {period}")
    }
}

pub fn weekday(day: usize, long: bool) -> &'static str {
    let days = match (current(), long) {
        ("es", true) => ["domingo", "lunes", "martes", "miércoles", "jueves", "viernes", "sábado"],
        ("es", false) => ["dom", "lun", "mar", "mié", "jue", "vie", "sáb"],
        ("zh", true) => ["星期日", "星期一", "星期二", "星期三", "星期四", "星期五", "星期六"],
        ("zh", false) => ["周日", "周一", "周二", "周三", "周四", "周五", "周六"],
        (_, true) => ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"],
        (_, false) => ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"],
    };
    days[day]
}

pub fn month_day(month: usize, day: impl std::fmt::Display) -> String {
    match current() {
        "zh" => format!("{}月{day}日", month + 1),
        "es" => {
            let names = ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic"];
            format!("{day} {}", names[month])
        }
        _ => {
            let names = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
            format!("{} {day}", names[month])
        }
    }
}

pub fn unavailable(what: &str, name: &str) -> String {
    fill(local(
        "{what} of {name} are not available in this app.",
        "Esta aplicación no permite acceder a «{what}» de {name}.",
        "此应用无法访问 {name} 的“{what}”。",
    ), &[("what", what), ("name", name)])
}

// Messages specific to this client. Shared text comes from the desktop catalogs.
fn gpui_message(key: &str) -> Option<&'static str> {
    Some(match key {
        "gpui.afterRun" => local("After run", "Al terminar", "运行后"),
        "gpui.completed" => local("Completed", "Finalizada", "已完成"),
        "gpui.stopped" => local("Stopped", "Detenida", "已停止"),
        "gpui.todayWord" => local("today", "hoy", "今天"),
        "gpui.tomorrowWord" => local("tomorrow", "mañana", "明天"),
        "gpui.afterThisRun" => local("After this run", "Tras esta ejecución", "本次运行之后"),
        "gpui.countOf" => local("{n} of {max}", "{n} de {max}", "{n} / {max}"),
        "gpui.editSchedule" => local("Edit schedule", "Editar programación", "编辑计划"),
        "gpui.frequency" => local("Frequency", "Frecuencia", "频率"),
        "gpui.hoursMinutes" => local("{h} h {m} min", "{h} h {m} min", "{h} 小时 {m} 分钟"),
        "gpui.openSession" => local("Open the session", "Abrir la sesión", "打开会话"),
        "gpui.openResult" => local("Open the result", "Abrir el resultado", "打开结果"),
        "gpui.showInTasks" => local("Show in Tasks", "Mostrar en Tareas", "在任务中显示"),
        "gpui.lastRuns" => local("Last runs", "Últimas ejecuciones", "最近运行"),
        "gpui.left" => local("{n} left", "Quedan {n}", "剩余 {n} 次"),
        "gpui.minutes" => local("{n} min", "{n} min", "{n} 分钟"),
        "gpui.noLimit" => local("No limit", "Sin límite", "无限制"),
        "gpui.runDone" => local("Done", "Hecha", "完成"),
        "gpui.runPending" => local("Pending", "Pendiente", "待运行"),
        "gpui.runs.one" => local("{n} run", "{n} ejecución", "{n} 次"),
        "gpui.runs.other" => local("{n} runs", "{n} ejecuciones", "{n} 次"),
        "gpui.scheduleBand" => local("Schedule", "Programación", "计划"),
        "gpui.searchProjects" => local("Search projects", "Buscar proyectos", "搜索项目"),
        "gpui.taskSendTitle" => local("Send task", "Enviar tarea", "发送任务"),
        "gpui.taskNewTitle" => local("New session", "Nueva sesión", "新建会话"),
        "gpui.taskSend" => local("Send", "Enviar", "发送"),
        "gpui.taskStart" => local("Start", "Iniciar", "启动"),
        "gpui.taskTo" => local("To", "Para", "发给"),
        "gpui.taskText" => local("Task", "Tarea", "任务"),
        "gpui.taskTextOptional" => local("Task · optional", "Tarea · opcional", "任务 · 可选"),
        "gpui.taskPlaceholder" => local("Task", "Tarea", "任务"),
        "gpui.taskProject" => local("Project", "Proyecto", "项目"),
        "gpui.taskWorktree" => local("Worktree", "Worktree", "Worktree"),
        "gpui.taskType" => local("Task type", "Tipo de tarea", "任务类型"),
        "gpui.taskChoose" => local("Choose a session or Skipper", "Elige una sesión o un Skipper", "选择会话或 Skipper"),
        "gpui.taskChooseType" => local("Choose a task type", "Elige un tipo de tarea", "选择任务类型"),
        "gpui.taskSearchTargets" => local("Search sessions and Skippers", "Buscar sesiones y Skippers", "搜索会话和 Skipper"),
        "gpui.taskSessions" => local("Sessions", "Sesiones", "会话"),
        "gpui.taskSkippers" => local("Skippers", "Skippers", "Skipper"),
        "gpui.taskSkipperWord" => local("Skipper", "Skipper", "Skipper"),
        "gpui.taskKeySend" => local("send", "enviar", "发送"),
        "gpui.taskKeyStart" => local("start", "iniciar", "启动"),
        "gpui.taskReplace" => local("Replace its task", "Reemplazar su tarea", "替换其任务"),
        "gpui.taskHeld" => local("{name} holds task {tasks}. Replace its task stops the current turn.", "{name} tiene la tarea {tasks}. Reemplazar su tarea detiene el turno actual.", "{name} 正在处理任务{tasks}。替换其任务会停止当前回合。"),
        "gpui.taskHeldMany" => local("{name} holds {n} tasks: {tasks}. Replace its tasks stops the current turn and closes all {n}.", "{name} tiene {n} tareas: {tasks}. Reemplazar sus tareas detiene el turno actual y cierra las {n}.", "{name} 正在处理 {n} 个任务：{tasks}。替换其任务会停止当前回合并关闭全部 {n} 个。"),
        "gpui.taskReplaceAll" => local("Replace its tasks", "Reemplazar sus tareas", "替换其任务"),
        "gpui.taskReplaceChanged" => local("The tasks changed. Check them, then replace again.", "Las tareas cambiaron. Revísalas y vuelve a reemplazar.", "任务已变化。请检查后再替换。"),
        "gpui.taskLost" => local("The Host no longer knows this send. Its result is not known. Check the Tasks list before you send again.", "El Host ya no conoce este envío. Su resultado no se conoce. Revisa la lista de tareas antes de volver a enviar.", "主机已不再记得这次发送，结果未知。再次发送前请查看任务列表。"),
        "gpui.taskLostStart" => local("The Host no longer knows this start. Its result is not known. Pick the session it made in To, or start another session.", "El Host ya no conoce este inicio. Su resultado no se conoce. Elige en Para la sesión que creó, o inicia otra sesión.", "主机已不再记得这次启动，结果未知。请在“发给”中选择它创建的会话，或启动另一个会话。"),
        "gpui.taskStartAnother" => local("Start another session", "Iniciar otra sesión", "启动另一个会话"),
        "gpui.taskVerifying" => local("The session of this task is not in the session list yet.", "La sesión de esta tarea aún no está en la lista de sesiones.", "此任务的会话尚未出现在会话列表中。"),
        "gpui.taskRestarted" => local("{name} restarted since the task was added. Pick a recipient again.", "{name} se reinició después de añadir la tarea. Elige de nuevo el destinatario.", "{name} 在添加任务后已重启。请重新选择接收方。"),
        "gpui.taskNoSnapshot" => local("Skiff cannot tell where this task goes. Pick a recipient to send the draft as a new task.", "Skiff no sabe adónde va esta tarea. Elige un destinatario para enviar el borrador como una tarea nueva.", "Skiff 无法确定此任务的去向。请选择接收方，把草稿作为新任务发送。"),
        "gpui.taskMoved" => local("This task goes to another session than To. Pick a recipient again.", "Esta tarea va a otra sesión distinta de Para. Elige de nuevo el destinatario.", "此任务发往的会话与“发给”不同。请重新选择接收方。"),
        "gpui.taskSendAgain" => local("Send again", "Enviar de nuevo", "重新发送"),
        "gpui.taskNotDelivered" => local("The task was not delivered. It waits in the Tasks list.", "La tarea no se entregó. Espera en la lista de tareas.", "任务未送达，正在任务列表中等待。"),
        "gpui.taskUnknown" => local("The Host did not answer in time. Send again asks for the same send.", "El Host no respondió a tiempo. Enviar de nuevo consulta el mismo envío.", "主机未及时响应。再次发送会查询同一次发送。"),
        "gpui.taskWorking" => local("{name} works on a turn. Send when it is idle.", "{name} trabaja en un turno. Envía cuando esté inactiva.", "{name} 正在进行一个回合。空闲时再发送。"),
        "gpui.taskWaiting" => local("{name} waits for you. Answer it in its pane.", "{name} te espera. Respóndele en su panel.", "{name} 在等你。请在其窗格中回应。"),
        "gpui.taskSessionGone" => local("The session is gone.", "La sesión ya no existe.", "该会话已不存在。"),
        "gpui.taskHostCannot" => local("This Host cannot send tasks. Update Skiff on it.", "Este Host no puede enviar tareas. Actualiza Skiff en él.", "此主机无法发送任务。请在其上更新 Skiff。"),
        "gpui.searchTaskTypes" => local("Search task types", "Buscar tipos de tarea", "搜索任务类型"),
        "gpui.current" => local("Current", "Actual", "当前"),
        "gpui.session" => local("Session", "Sesión", "会话"),
        "gpui.showLess" => local("Show less", "Mostrar menos", "收起"),
        "gpui.showTask" => local("Show all", "Mostrar todo", "全部显示"),
        "gpui.stopAfter" => local("Stop after", "Detener tras", "运行上限"),
        "gpui.taskCheckWarning" => local("Saved. Startup warning — {error}", "Guardado. Aviso de inicio — {error}", "已保存。启动警告 — {error}"),
        "gpui.taskCheckNote" => local(
            "Saving starts the command for up to two seconds without sending a prompt. Some agents charge for startup.",
            "Al guardar, el comando se ejecuta hasta dos segundos sin enviar una solicitud. Algunos agentes cobran por el inicio.",
            "保存时会运行命令最多两秒，不发送提示。部分智能体会收取启动费用。",
        ),
        "gpui.taskInstructions" => local("Task instructions", "Instrucciones de la tarea", "任务说明"),
        "gpui.today" => local("Today {time}", "Hoy {time}", "今天 {time}"),
        "gpui.untilGoal" => local("Until goal", "Hasta el objetivo", "直到达标"),
        "gpui.skipperGroupRename" => local("Rename group…", "Renombrar grupo…", "重命名组…"),
        "gpui.skipperGroupPick" => local(
            "Select Skippers in the Skippers list",
            "Seleccionar Skippers en la lista de Skippers",
            "在 Skippers 列表中选择 Skipper",
        ),
        "gpui.skipperGroupHost" => local(
            "One Host per group",
            "Un Host por grupo",
            "组内成员必须在同一 Host 上",
        ),
        "gpui.skippersSelected" => local(
            "{count} Skippers selected",
            "{count} Skippers seleccionados",
            "已选择 {count} 个 Skipper",
        ),
        "gpui.skipperGroupSelected" => local("Group selected", "Agrupar seleccionados", "将所选项分组"),
        "gpui.skipperGroupMake" => local(
            "Make a group from the selected Skippers",
            "Crear un grupo con los Skippers seleccionados",
            "将所选 Skipper 组成一组",
        ),
        "gpui.skipperGroupLeave" => local(
            "On a Skipper group head, ungroup. On a member, take it out of the group",
            "En la cabecera de un grupo de Skippers, desagrupar. En un miembro, quitarlo del grupo",
            "在 Skipper 组标题上取消分组；在成员上将其移出该组",
        ),
        "gpui.skipperGroupName" => local("Group name", "Nombre del grupo", "组名称"),
        "gpui.updates" => local("Updates", "Actualizaciones", "更新"),
        "gpui.updateReloads" => local(
            "After an update, Skiff reloads skiffd. Sessions keep running.",
            "Después de una actualización, Skiff recarga skiffd. Las sesiones siguen activas.",
            "更新后，Skiff 会重新加载 skiffd。会话会继续运行。",
        ),
        "gpui.desktopUpdates" => local("Skiff on this computer", "Skiff en este equipo", "此电脑上的 Skiff"),
        "gpui.autoCheck" => local(
            "Check for updates automatically",
            "Buscar actualizaciones automáticamente",
            "自动检查更新",
        ),
        "gpui.autoDownload" => local(
            "Download updates automatically",
            "Descargar actualizaciones automáticamente",
            "自动下载更新",
        ),
        "gpui.autoInstall" => local(
            "Download automatically and install on quit",
            "Descargar automáticamente e instalar al salir",
            "自动下载并在退出时安装",
        ),
        "gpui.managedServers" => local(
            "Managed remote servers",
            "Servidores remotos administrados",
            "托管的远程服务器",
        ),
        "gpui.managedUpdates" => local(
            "Check for updates on connection",
            "Buscar actualizaciones al conectar",
            "连接时检查更新",
        ),
        "gpui.hostUpdateCheck" => local(
            "Check for Skiff updates on {name} automatically",
            "Buscar actualizaciones de Skiff en {name} automáticamente",
            "自动检查 {name} 上的 Skiff 更新",
        ),
        "gpui.updateSaveFailed" => local(
            "Could not save the update setting.",
            "No se pudo guardar el ajuste de actualización.",
            "无法保存更新设置。",
        ),
        "gpui.acceptIdentity" => local("Accept identity…", "Aceptar identidad…", "接受身份…"),
        "gpui.agentFolder" => local(
            "Skiff agent folder unavailable",
            "La carpeta del agente de Skiff no está disponible",
            "Skiff 代理文件夹不可用",
        ),
        "gpui.checkSkippers" => local(
            "The fleet changed. Check its Skippers.",
            "La flota cambió. Comprueba sus Skippers.",
            "舰队已更改。请检查其 Skipper。",
        ),
        "gpui.cliMissing" => local(
            "Skiff is missing a part it needs. Reinstall Skiff.",
            "A Skiff le falta una parte que necesita. Reinstala Skiff.",
            "Skiff 缺少所需的组件。请重新安装 Skiff。",
        ),
        // Classic 2.4.5 uses the same terminal notice in every language.
        "gpui.terminalCopied" => "Copied",
        "gpui.clipboardChanged" => local(
            "Host connection changed.",
            "La conexión con el Host cambió.",
            "Host 连接已更改。",
        ),
        "gpui.clipboardClosed" => local(
            "Host connection closed.",
            "Se cerró la conexión con el Host.",
            "Host 连接已关闭。",
        ),
        "gpui.closedProject" => local("Closed project", "Proyecto cerrado", "已关闭的项目"),
        "gpui.defaultApp" => local("default app", "aplicación predeterminada", "默认应用"),
        "gpui.development" => local(
            "A development build does not update itself.",
            "Una versión de desarrollo no se actualiza sola.",
            "开发版本不会自行更新。",
        ),
        "gpui.disconnected" => local("Connection closed", "Conexión cerrada", "连接已关闭"),
        "gpui.duplicateName" => local(
            "Another Host has this name.",
            "Otro Host tiene este nombre.",
            "另一台 Host 已使用此名称。",
        ),
        "gpui.emptyGroup" => local(
            "Group has no available pane",
            "El grupo no tiene paneles disponibles",
            "组中没有可用窗格",
        ),
        "gpui.emptyPaneClosed" => local("Empty pane closed", "Panel vacío cerrado", "空窗格已关闭"),
        "gpui.enableAgent" => local(
            "No agent is on. Turn one on in Settings › Agents.",
            "No hay agentes activos. Activa uno en Ajustes › Agentes.",
            "没有已启用的代理。请在设置 › 代理中启用一个。",
        ),
        "gpui.diffStep" => local(
            "In a diff preview, the previous or next changed file",
            "En la vista previa de un diff, el archivo cambiado anterior o siguiente",
            "在差异预览中，上一个或下一个已更改的文件",
        ),
        "gpui.keyChanges" => local(
            "Show Changes of the selected pane's worktree",
            "Mostrar Cambios del worktree del panel seleccionado",
            "显示所选窗格的 worktree 的更改",
        ),
        "gpui.keyFiles" => local(
            "Show Files of the selected pane's worktree",
            "Mostrar Archivos del worktree del panel seleccionado",
            "显示所选窗格的 worktree 的文件",
        ),
        "gpui.keyTasks" => local(
            "Show Tasks in the Ledger",
            "Mostrar Tareas en el Ledger",
            "在 Ledger 中显示任务",
        ),
        "gpui.keySchedules" => local(
            "Show Schedules in the Ledger",
            "Mostrar Programaciones en el Ledger",
            "在 Ledger 中显示计划",
        ),
        "gpui.keyRegionLeft" => local(
            "The pane to the left, else one region to the left: Ledger, panes, list. In the list, to the project row or the Skipper group. In Settings, to the section tabs. In mission control, the nearest card to the left",
            "El panel de la izquierda; si no hay, una región a la izquierda: Ledger, paneles, lista. En la lista, a la fila del proyecto o al grupo de Skippers. En Ajustes, a las pestañas de sección. En el control de misión, la tarjeta más cercana a la izquierda",
            "左侧的窗格；没有时向左移动一个区域：Ledger、窗格、列表。在列表中，移到项目行或 Skipper 组。在设置中，移到分区标签。在任务控制中，移到左侧最近的卡片",
        ),
        "gpui.keyRegionRight" => local(
            "The pane to the right, else one region to the right: list, panes, Ledger. The Ledger takes the keys at its current row. In Settings, into the section. In mission control, the nearest card to the right",
            "El panel de la derecha; si no hay, una región a la derecha: lista, paneles, Ledger. El Ledger toma las teclas en su fila actual. En Ajustes, dentro de la sección. En el control de misión, la tarjeta más cercana a la derecha",
            "右侧的窗格；没有时向右移动一个区域：列表、窗格、Ledger。Ledger 在当前行接收按键。在设置中，进入分区。在任务控制中，移到右侧最近的卡片",
        ),
        "gpui.keySessionNext" => local(
            "Next row in the list: worktree, group, session, Changes or Files. A change or file shows its preview, which takes the keys. Changes, Files and folders keep the keys: Space opens or closes them. In Settings, the next section. In mission control, the nearest card below. In the Ledger, the next view",
            "Fila siguiente de la lista: worktree, grupo, sesión, Cambios o Archivos. Un cambio o un archivo muestra su vista previa, que toma las teclas. Cambios, Archivos y las carpetas conservan las teclas: Espacio los abre o los cierra. En Ajustes, la sección siguiente. En el control de misión, la tarjeta más cercana hacia abajo. En el Ledger, la vista siguiente",
            "列表中的下一行：worktree、组、会话、更改或文件。更改或文件会显示预览，预览接管按键。更改、文件和文件夹保留按键：空格键打开或关闭它们。在设置中，下一个分区。在任务控制中，下方最近的卡片。在 Ledger 中，下一个视图",
        ),
        "gpui.keySessionPrev" => local(
            "Previous row in the list. In Settings, the previous section. In mission control, the nearest card above. In the Ledger, the previous view",
            "Fila anterior de la lista. En Ajustes, la sección anterior. En el control de misión, la tarjeta más cercana hacia arriba. En el Ledger, la vista anterior",
            "列表中的上一行。在设置中，上一个分区。在任务控制中，上方最近的卡片。在 Ledger 中，上一个视图",
        ),
        "gpui.ledgerViewStep" => local(
            "The previous or next view: Tasks, Schedules, Changes, Files",
            "La vista anterior o siguiente: Tareas, Programaciones, Cambios, Archivos",
            "上一个或下一个视图：任务、计划、更改、文件",
        ),
        "gpui.keyRegionNext" => local(
            "Next region: list, panes, Ledger",
            "Región siguiente: lista, paneles, Ledger",
            "下一个区域：列表、窗格、Ledger",
        ),
        "gpui.keyRegionPrev" => local(
            "Previous region",
            "Región anterior",
            "上一个区域",
        ),
        "gpui.cmdTasks" => local(
            "Tasks",
            "Tareas",
            "任务",
        ),
        "gpui.cmdSchedules" => local(
            "Schedules",
            "Programaciones",
            "计划",
        ),
        "gpui.cmdBoardSchedules" => local(
            "Schedules in mission control",
            "Programaciones en el control de misión",
            "任务控制中的计划",
        ),
        "gpui.ledgerRail" => local(
            "Highlight a view. Enter or Space shows it",
            "Resaltar una vista. Intro o Espacio la muestra",
            "高亮一个视图。Enter 或空格键显示它",
        ),
        "gpui.ledgerHead" => local(
            "Rail, head buttons and fields, current row",
            "Carril, botones y campos de la cabecera, fila actual",
            "侧栏、标题按钮和字段、当前行",
        ),
        "gpui.ledgerWork" => local(
            "Preview the previous or next row, or the first or last",
            "Vista previa de la fila anterior o siguiente, o de la primera o la última",
            "预览上一行或下一行，或第一行或最后一行",
        ),
        "gpui.ledgerFold" => local(
            "Open or close the folder",
            "Abrir o cerrar la carpeta",
            "打开或关闭文件夹",
        ),
        "gpui.ledgerWorktree" => local(
            "Open the worktree picker",
            "Abrir el selector de worktree",
            "打开 worktree 选择器",
        ),
        "gpui.ledgerLeaveField" => local(
            "Close the list, then leave the field",
            "Cerrar la lista y después salir del campo",
            "关闭列表，然后离开字段",
        ),
        "gpui.schedulesWatch" => local(
            "Open the schedule",
            "Abrir la programación",
            "打开计划",
        ),
        "gpui.schedulesRun" => local(
            "Go to the run's task or result",
            "Ir a la tarea o al resultado de la ejecución",
            "转到该次运行的任务或结果",
        ),
        "gpui.schedulesBack" => local(
            "Back: from the fields to the schedule, from the schedule to the list",
            "Atrás: de los campos a la programación, de la programación a la lista",
            "返回：从字段回到计划，从计划回到列表",
        ),
        "gpui.dropEditsTitle" => local(
            "Drop the changes to {name}?",
            "¿Descartar los cambios de {name}?",
            "放弃对 {name} 的更改？",
        ),
        "gpui.dropEditsBody" => local(
            "The schedule keeps its saved values.",
            "La programación conserva sus valores guardados.",
            "计划保留已保存的值。",
        ),
        "gpui.dropEdits" => local(
            "Drop changes",
            "Descartar cambios",
            "放弃更改",
        ),
        "gpui.backToSkipper" => local(
            "Back to {name}",
            "Volver a {name}",
            "返回 {name}",
        ),
        "gpui.keyBack" => local(
            "Back to the last session. In the Skippers view, from a child to its Skipper",
            "Volver a la última sesión. En la vista Skippers, de un hijo a su Skipper",
            "返回上一个会话。在 Skippers 视图中，从子会话返回其 Skipper",
        ),
        "gpui.ledgerBack" => local(
            "Close the preview, then back to the pane",
            "Cerrar la vista previa y volver al panel",
            "关闭预览，然后回到窗格",
        ),
        "gpui.keyLedger" => local(
            "Fold or open the Ledger panel at the right of the panes. Maximize hides it. In mission control, fold or open the panel under the canvas",
            "Plegar o abrir el panel Ledger a la derecha de los paneles. Maximizar lo oculta. En el control de misión, pliega o abre el panel bajo el lienzo",
            "折叠或打开窗格右侧的 Ledger 面板。最大化时隐藏。在任务控制中，折叠或打开画布下方的面板",
        ),
        "gpui.filesUnavailable" => local(
            "Files are unavailable.",
            "Los archivos no están disponibles.",
            "文件不可用。",
        ),
        "gpui.fleetChanged" => local(
            "The fleet changed. Open the menu again.",
            "La flota cambió. Vuelve a abrir el menú.",
            "舰队已更改。请重新打开菜单。",
        ),
        "gpui.fleetSkipperChanged" => local(
            "Fleet Skipper changed. Open the menu again.",
            "El Skipper de la flota cambió. Vuelve a abrir el menú.",
            "舰队 Skipper 已更改。请重新打开菜单。",
        ),
        "gpui.fleets" => local("Fleets", "Flotas", "舰队"),
        "gpui.fold" => local("Fold", "Plegar", "折叠"),
        "gpui.foldPanel" => local("Fold the panel", "Plegar el panel", "折叠面板"),
        "gpui.groupChanged" => local("Group changed", "El grupo cambió", "组已更改"),
        "gpui.groupClosed" => local("Group closed", "Grupo cerrado", "组已关闭"),
        "gpui.groupFolder" => local(
            "Group folder unavailable",
            "La carpeta del grupo no está disponible",
            "组文件夹不可用",
        ),
        "gpui.hideOthers" => local("Hide Others", "Ocultar las demás", "隐藏其他应用"),
        "gpui.aboutApp" => local("App (GPUI)", "App (GPUI)", "应用 (GPUI)"),
        "gpui.hideSkiff" => local("Hide {app}", "Ocultar {app}", "隐藏 {app}"),
        "gpui.hostConnected" => local(
            "This Host is already connected.",
            "Este Host ya está conectado.",
            "此 Host 已连接。",
        ),
        "gpui.hostGone" => local(
            "That Host is not in the list any more.",
            "Ese Host ya no está en la lista.",
            "该 Host 已不在列表中。",
        ),
        "gpui.identityChanged" => local(
            "Host identity changed.",
            "La identidad del Host cambió.",
            "Host 身份已更改。",
        ),
        "gpui.mainMenu" => local("Main menu", "Menú principal", "主菜单"),
        "gpui.makeKey" => local(
            "This computer has no SSH key. Make one first.",
            "Este equipo no tiene clave SSH. Crea una primero.",
            "此计算机没有 SSH 密钥。请先创建密钥。",
        ),
        "gpui.maximize" => local("Maximize", "Maximizar", "最大化"),
        "gpui.minimize" => local("Minimize", "Minimizar", "最小化"),
        "gpui.newSchedule" => local("New schedule…", "Nueva programación…", "新建计划…"),
        "gpui.nextMatch" => local("Next match", "Coincidencia siguiente", "下一个匹配项"),
        "gpui.noCache" => local(
            "This computer has no cache folder.",
            "Este equipo no tiene carpeta de caché.",
            "此计算机没有缓存文件夹。",
        ),
        "gpui.noHome" => local(
            "This computer gives Skiff no home folder.",
            "Este equipo no proporciona una carpeta personal a Skiff.",
            "此计算机未向 Skiff 提供主文件夹。",
        ),
        "gpui.noIdentity" => local(
            "This Host reported no new identity to accept.",
            "Este Host no indicó ninguna identidad nueva que aceptar.",
            "此 Host 未报告可接受的新身份。",
        ),
        "gpui.noLedgerFolder" => local(
            "the ledger has no folder",
            "el Ledger no tiene carpeta",
            "Ledger 没有文件夹",
        ),
        "gpui.noLog" => local(
            "No session log: the lanes start when this view opened.",
            "Sin registro de sesiones. Las filas empiezan al abrir esta vista.",
            "没有会话日志。各行从打开此视图时开始。",
        ),
        "gpui.noSessions" => local(
            "No sessions to theme",
            "No hay sesiones a las que aplicar el tema",
            "没有可应用主题的会话",
        ),
        "gpui.unsupportedPackage" => local(
            "Updates require a Skiff package for Linux x86_64.",
            "Las actualizaciones requieren un paquete de Skiff para Linux x86_64.",
            "更新需要 Linux x86_64 版 Skiff 软件包。",
        ),
        "gpui.noNewer" => local(
            "Skiff {version} has no available updates.",
            "No hay una versión posterior a Skiff {version}.",
            "没有比 Skiff {version} 更新的版本。",
        ),
        "gpui.authFailed" => local(
            "The system did not authorize the update. Try again or install the package manually.",
            "El sistema no autorizó la actualización. Reintenta o instala el paquete manualmente.",
            "系统未授权更新。请重试或手动安装软件包。",
        ),
        "gpui.installFailed" => local(
            "Installation failed. Try again or open the download folder to install the package manually.",
            "Falló la instalación. Reintenta o abre la carpeta de descarga para instalar el paquete manualmente.",
            "安装失败。请重试或打开下载文件夹手动安装软件包。",
        ),
        "gpui.invalidPackage" => local(
            "Skiff could not verify the package. Download the update again.",
            "Skiff no pudo verificar el paquete. Descarga la actualización de nuevo.",
            "Skiff 无法验证软件包。请重新下载更新。",
        ),
        "gpui.unconfirmed" => local(
            "Skiff could not confirm the installed version. Check for updates again.",
            "Skiff no pudo confirmar la versión instalada. Vuelve a buscar actualizaciones.",
            "Skiff 无法确认已安装的版本。请重新检查更新。",
        ),
        "gpui.updateInstalled" => local("Update installed", "Actualización instalada", "更新已安装"),
        "gpui.installed" => local(
            "Skiff {version} installed",
            "Skiff {version} instalado",
            "已安装 Skiff {version}",
        ),
        "gpui.restartApp" => local("Restart Skiff", "Reiniciar Skiff", "重启 Skiff"),
        "gpui.restartFailed" => local(
            "Skiff could not restart. Try again or close and reopen Skiff.",
            "Skiff no pudo reiniciarse. Reintenta o cierra y vuelve a abrir Skiff.",
            "Skiff 无法重启。请重试或关闭并重新打开 Skiff。",
        ),
        "gpui.runImage" => local(
            "In file properties, allow {path} to run as a program. Close Skiff and open the new AppImage.",
            "En las propiedades de {path}, permite su ejecución como programa. Cierra Skiff y abre la nueva AppImage.",
            "在文件属性中允许将 {path} 作为程序运行。关闭 Skiff，然后打开新的 AppImage。",
        ),
        "gpui.extractArchive" => local(
            "Extract {path} to a new folder. Close Skiff. Open bin/skiff-gpui in the new folder.",
            "Extrae {path} en una carpeta nueva. Cierra Skiff. Abre bin/skiff-gpui en la carpeta nueva.",
            "将 {path} 解压到新文件夹。关闭 Skiff，打开新文件夹中的 bin/skiff-gpui。",
        ),
        "gpui.opening" => local("Opening…", "Abriendo…", "正在打开…"),
        "gpui.checkFailed" => local(
            "Skiff could not retrieve or verify the update information.",
            "Skiff no pudo obtener o verificar la información de actualización.",
            "Skiff 无法获取或验证更新信息。",
        ),
        "gpui.downloadFailed" => local(
            "Skiff could not download and verify the package.",
            "Skiff no pudo descargar y verificar el paquete.",
            "Skiff 无法下载并验证软件包。",
        ),
        "gpui.openFailed" => local(
            "Skiff could not verify or open the download.",
            "Skiff no pudo verificar o abrir la descarga.",
            "Skiff 无法验证或打开下载的文件。",
        ),
        "gpui.noUpdateKey" => local(
            "This build has no update key.",
            "Esta versión no tiene clave de actualización.",
            "此版本没有更新密钥。",
        ),
        "gpui.notGrouped" => local(
            "Session is no longer grouped",
            "La sesión ya no pertenece al grupo",
            "会话已不在组中",
        ),
        "gpui.openList" => local("Open the list", "Abrir la lista", "打开列表"),
        "gpui.paneClosed" => local("Pane closed", "Panel cerrado", "窗格已关闭"),
        "gpui.paneSeparate" => local(
            "Pane closed. The new session opened separately.",
            "Se cerró el panel. La sesión nueva se abrió por separado.",
            "窗格已关闭。新会话已单独打开。",
        ),
        "gpui.pickServer" => local(
            "Pick a server or type its address.",
            "Elige un servidor o escribe su dirección.",
            "选择服务器或输入其地址。",
        ),
        "gpui.pickerClosed" => local(
            "Folder picker closed",
            "Se cerró el selector de carpetas",
            "文件夹选择器已关闭",
        ),
        "gpui.port" => local(
            "Type a port from 1 to 65535.",
            "Escribe un puerto del 1 al 65535.",
            "输入 1 到 65535 之间的端口号。",
        ),
        "gpui.previews" => local("File previews", "Vistas previas de archivos", "文件预览"),
        "gpui.previousMatch" => local("Previous match", "Coincidencia anterior", "上一个匹配项"),
        "gpui.projectMenu" => local("Project menu", "Menú del proyecto", "项目菜单"),
        "gpui.restartSkipper" => local(
            "The fleet changed. Start the Skipper again.",
            "La flota cambió. Vuelve a iniciar el Skipper.",
            "舰队已更改。请重新启动 Skipper。",
        ),
        "gpui.restore" => local("Restore", "Restaurar", "还原"),
        "gpui.scheduleFailed" => local("skiff schedule failed", "falló skiff schedule", "skiff schedule 失败"),
        "gpui.scheduleMenu" => local("Schedule menu", "Menú de programación", "计划菜单"),
        "gpui.serviceChanged" => local(
            "The connection to the projects service changed during the read. Skiff reads again.",
            "La conexión con el servicio de proyectos cambió durante la lectura. Skiff vuelve a leer los datos.",
            "读取期间项目服务连接已更改。Skiff 将重新读取。",
        ),
        "gpui.selectionChanged" => local(
            "The selection changed. Review it again.",
            "La selección cambió. Revísala de nuevo.",
            "所选内容已更改。请重新检查。",
        ),
        "gpui.togglePick" => local("Select or deselect a pane or group", "Seleccionar o deseleccionar un panel o grupo", "选择或取消选择窗格或组"),
        "gpui.fullGroup" => local("Group {name} · Selected", "Grupo {name} · Seleccionado", "组 {name} · 已全选"),
        "gpui.partialGroup" => local("Group {name} · Partly selected", "Grupo {name} · Selección parcial", "组 {name} · 已部分选择"),
        "gpui.batchKey" => local("End sessions or remove empty groups", "Finalizar sesiones o eliminar grupos vacíos", "结束会话或移除空组"),
        "gpui.rangeKey" => local("Extend the Tree selection", "Ampliar la selección del árbol", "扩展树中所选范围"),
        "gpui.picks" => local("Empty groups {groups} · Panes {panes}", "Grupos vacíos {groups} · Paneles {panes}", "空组 {groups} · 窗格 {panes}"),
        "gpui.removeGroup" => local("Remove empty group…", "Eliminar grupo vacío…", "移除空组…"),
        "gpui.removeSelected" => local("Remove selected…", "Eliminar selección…", "移除所选项…"),
        "gpui.endRemoveSelected" => local("End and remove…", "Finalizar y eliminar…", "结束并移除…"),
        "gpui.removeEmptyTitle" => local("Remove selected empty groups?", "¿Eliminar los grupos vacíos seleccionados?", "移除所选空组？"),
        "gpui.mixedTitle" => local("End sessions and remove empty groups?", "¿Finalizar sesiones y eliminar grupos vacíos?", "结束会话并移除空组？"),
        "gpui.mixedAction" => local("End and remove", "Finalizar y eliminar", "结束并移除"),
        "gpui.endSelected" => local("End selected…", "Finalizar selección…", "结束所选会话…"),
        "gpui.unsavedWork" => local("Unsaved terminal work is lost.", "Se pierde el trabajo sin guardar en la terminal.", "终端中未保存的工作将丢失。"),
        "gpui.foldGroup" => local("Open or fold a group", "Abrir o contraer un grupo", "展开或折叠组"),
        "gpui.endLive" => local("End", "Finalizar", "结束"),
        "gpui.removeExited" => local("Remove", "Eliminar", "移除"),
        "gpui.sessionChanged" => local("Session changed", "La sesión cambió", "会话已更改"),
        "gpui.sessionClosed" => local("Session closed", "Sesión cerrada", "会话已关闭"),
        "gpui.sessionsChanged" => local(
            "Project sessions changed. Open the menu again.",
            "Las sesiones del proyecto cambiaron. Vuelve a abrir el menú.",
            "项目会话已更改。请重新打开菜单。",
        ),
        "gpui.showAll" => local("Show All", "Mostrar todo", "全部显示"),
        "gpui.shownHost" => local(
            "This window shows that Host. Pick another Host first.",
            "Esta ventana muestra ese Host. Elige otro Host primero.",
            "此窗口正在显示该 Host。请先选择其他 Host。",
        ),
        "gpui.singleName" => local(
            "Type a name on one line.",
            "Escribe un nombre en una sola línea.",
            "在一行内输入名称。",
        ),
        "gpui.skipperClosed" => local("The Skipper closed", "El Skipper se cerró", "Skipper 已关闭"),
        "gpui.skipperMessage" => local(
            "The Skipper did not receive its first message",
            "El Skipper no recibió su primer mensaje",
            "Skipper 未收到第一条消息",
        ),
        "gpui.skipperNotReady" => local(
            "The Skipper was not ready for its first message",
            "El Skipper no estaba listo para recibir su primer mensaje",
            "Skipper 尚未准备好接收第一条消息",
        ),
        "gpui.splitChildren" => local(
            "Children in a split",
            "Sesiones secundarias en una división",
            "拆分中的子会话",
        ),
        "gpui.startAgent" => local(
            "Skiff did not start the Skiff agent",
            "Skiff no inició el agente de Skiff",
            "Skiff 未能启动 Skiff 代理",
        ),
        "gpui.unavailable" => local("Action unavailable", "Acción no disponible", "操作不可用"),
        "gpui.unfold" => local("Unfold", "Desplegar", "展开"),
        "gpui.unlockKey" => local(
            "Your SSH key is locked. Unlock it first.",
            "Tu clave SSH está bloqueada. Desbloquéala primero.",
            "SSH 密钥已锁定。请先解锁。",
        ),
        "gpui.watcherLog" => local(
            "Watcher log unavailable",
            "El registro del vigilante no está disponible",
            "监视器日志不可用",
        ),
        "gpui.watcherRecovered" => local(
            "Watcher no longer reports a failure",
            "El vigilante ya no indica un fallo",
            "监视器不再报告故障",
        ),
        "gpui.watcherRunning" => local(
            "A watcher already runs",
            "Ya hay un vigilante en ejecución",
            "已有监视器在运行",
        ),
        "gpui.watchers" => local("Watchers", "Vigilantes", "监视器"),
        "gpui.worktreeUnavailable" => local(
            "Worktree unavailable",
            "Worktree no disponible",
            "worktree 不可用",
        ),
        "gpui.staleHost" => local(
            "Skiff cannot read the state of {name}. Check again.",
            "Skiff no puede leer el estado de {name}. Vuelve a comprobarlo.",
            "Skiff 无法读取 {name} 的状态。请重新检查。",
        ),
        "gpui.passwordFailed" => local(
            "The password did not work. Nothing changed on {name}.",
            "La contraseña no funcionó. No se cambió nada en {name}.",
            "密码无效。{name} 上没有任何更改。",
        ),
        "gpui.daemonStops" => local(
            "skiffd on {name} stops right after it starts.",
            "skiffd se detiene en {name} justo después de iniciarse.",
            "{name} 上的 skiffd 启动后立即停止。",
        ),
        "gpui.hostStops" => local(
            "skiff-host on {name} stops right after it starts. Sessions work.",
            "skiff-host se detiene en {name} justo después de iniciarse. Las sesiones funcionan.",
            "{name} 上的 skiff-host 启动后立即停止。会话仍可用。",
        ),
        "gpui.getBundle" => local(
            "Get Skiff {VERSION} for {os} {arch}",
            "Descargar Skiff {VERSION} para {os} {arch}",
            "获取适用于 {os} {arch} 的 Skiff {VERSION}",
        ),
        "gpui.localSilent" => local(
            "skiffd on this computer does not answer: {e}",
            "skiffd no responde en este equipo: {e}",
            "本机上的 skiffd 无响应：{e}",
        ),
        "gpui.olderHost" => local(
            "{destination} runs an older Skiff. Update Skiff on {destination}.",
            "{destination} usa una versión anterior de Skiff. Actualiza Skiff en {destination}.",
            "{destination} 使用旧版 Skiff。请在 {destination} 上更新 Skiff。",
        ),
        "gpui.newerHost" => local(
            "{destination} runs a newer Skiff. This computer runs {version}. Update Skiff on this computer.",
            "{destination} usa una versión más reciente de Skiff. Este equipo usa {version}. Actualiza Skiff en este equipo.",
            "{destination} 使用较新的 Skiff。本机版本为 {version}。请在本机更新 Skiff。",
        ),
        "gpui.identityMismatch" => local(
            "{destination} answers as another Skiff Host than before. Skiff stopped and sends nothing to it. If you expect this, as after Skiff was reinstalled there, accept the new identity.",
            "{destination} responde como un Host de Skiff distinto al anterior. Skiff se detuvo y no le envía nada. Si esperabas este cambio, por ejemplo tras reinstalar Skiff, acepta la nueva identidad.",
            "{destination} 返回的 Skiff Host 身份与之前不同。Skiff 已停止，不再向其发送数据。如果此更改符合预期，例如刚在该主机上重新安装了 Skiff，请接受新身份。",
        ),
        "gpui.badReply" => local(
            "Skiff cannot read the replies from the sessions service on {destination}. Settings › Hosts checks {destination}.",
            "Skiff no puede leer las respuestas del servicio de sesiones de {destination}. Ajustes › Hosts comprueba {destination}.",
            "Skiff 无法读取 {destination} 上会话服务的响应。可在设置 › Host 中检查 {destination}。",
        ),
        "gpui.silentHost" => local(
            "skiffd on {destination} did not answer within {seconds} s. Settings › Hosts checks {destination}.",
            "skiffd no respondió en {destination} en {seconds} s. Ajustes › Hosts comprueba {destination}.",
            "{destination} 上的 skiffd 在 {seconds} 秒内未响应。可在设置 › Host 中检查 {destination}。",
        ),
        "gpui.sshFailed" => local(
            "Cannot reach skiffd on {destination} over ssh. Settings › Hosts checks {destination} and finds the cause.",
            "No se puede conectar con skiffd en {destination} por SSH. Ajustes › Hosts comprueba {destination} y busca la causa.",
            "无法通过 SSH 连接到 {destination} 上的 skiffd。可在设置 › Host 中检查 {destination} 并查找原因。",
        ),
        "gpui.outsideAgent" => local(
            "{path} is not in the agent folder",
            "{path} no está en la carpeta del agente",
            "{path} 不在代理文件夹内",
        ),
        "gpui.notFile" => local(
            "{path} is not a file",
            "{path} no es un archivo",
            "{path} 不是文件",
        ),
        "gpui.notFolder" => local(
            "{path} is not a folder",
            "{path} no es una carpeta",
            "{path} 不是文件夹",
        ),
        "gpui.diskOpen" => local(
            "Skiff does not open {name} from Disk use. Set a command for it in Settings › Open with.",
            "Skiff no abre {name} desde Uso del disco. Configura un comando en Ajustes › Abrir con.",
            "Skiff 无法从磁盘占用中打开 {name}。请在设置 › 打开方式中为其设置命令。",
        ),
        "gpui.worktreeGone" => local(
            "The worktree folder is gone: {path}",
            "La carpeta del worktree ya no existe: {path}",
            "worktree 文件夹已不存在：{path}",
        ),
        "gpui.cliGone" => local(
            "Skiff's CLI is missing: {path}",
            "No se encuentra la interfaz de línea de comandos de Skiff: {path}",
            "找不到 Skiff 命令行工具：{path}",
        ),
        "gpui.fleetVersion" => local(
            "skiffd {version} cannot start a fleet Skipper. Update Skiff first",
            "skiffd {version} no puede iniciar un Skipper de flota. Actualiza Skiff primero",
            "skiffd {version} 无法启动舰队 Skipper。请先更新 Skiff",
        ),
        "gpui.daemonClosed" => local(
            "skiffd closed the connection",
            "skiffd cerró la conexión",
            "skiffd 已关闭连接",
        ),
        "gpui.serviceStart" => local(
            "Skiff cannot start the projects service on this computer ({error}). It tries again on its own.",
            "Skiff no puede iniciar el servicio de proyectos en este equipo ({error}). Vuelve a intentarlo automáticamente.",
            "Skiff 无法在本机启动项目服务（{error}）。Skiff 会自动重试。",
        ),
        "gpui.serviceStopped" => local(
            "The projects service did not start on this computer, so Skiff cannot show the projects. It starts the service again on its own.",
            "El servicio de proyectos no se inició en este equipo. Skiff no puede mostrar los proyectos. Vuelve a iniciar el servicio automáticamente.",
            "本机项目服务未启动，Skiff 无法显示项目。Skiff 会自动重新启动该服务。",
        ),
        "gpui.serviceMismatch" => local(
            "The projects service answers as another Skiff Host than the sessions service. Skiff sends it nothing and checks again on its own.",
            "Los servicios de proyectos y de sesiones responden como Hosts distintos. Skiff no envía nada al servicio de proyectos y vuelve a comprobarlo automáticamente.",
            "项目服务与会话服务返回的 Skiff Host 身份不同。Skiff 不向项目服务发送数据，并会自动重新检查。",
        ),
        "gpui.serviceBuild" => local(
            "The projects service on this computer is from another Skiff build, and Skiff could not replace it. It checks again on its own.",
            "El servicio de proyectos de este equipo pertenece a otra versión de Skiff. Skiff no pudo sustituirlo. Vuelve a comprobarlo automáticamente.",
            "本机项目服务来自其他版本的 Skiff。Skiff 无法替换它，会自动重新检查。",
        ),
        "gpui.serviceDown" => local(
            "Skiff cannot reach the projects service on this computer. It checks again on its own.",
            "Skiff no puede conectar con el servicio de proyectos en este equipo. Vuelve a comprobarlo automáticamente.",
            "Skiff 无法连接本机项目服务，会自动重新检查。",
        ),
        "gpui.noConfig" => local(
            "Skiff has no config folder",
            "Skiff no tiene carpeta de configuración",
            "Skiff 没有配置文件夹",
        ),
        "gpui.createFolder" => local(
            "cannot create {path}: {e}",
            "no se puede crear {path}: {e}",
            "无法创建 {path}：{e}",
        ),
        "gpui.workspaceList" => local(
            "not a valid workspace file: {what} is not a list",
            "archivo de espacio de trabajo no válido: {what} no es una lista",
            "工作区文件无效：{what} 不是列表",
        ),
        "gpui.workspaceText" => local(
            "not a valid workspace file: {what} holds a value that is no text",
            "archivo de espacio de trabajo no válido: {what} contiene un valor que no es texto",
            "工作区文件无效：{what} 包含非文本值",
        ),
        "gpui.absolutePath" => local(
            "project \"{p}\" is not an absolute path",
            "la ruta del proyecto «{p}» no es absoluta",
            "项目“{p}”的路径不是绝对路径",
        ),
        "gpui.invalidWorkspace" => local(
            "not a valid workspace file: {e}",
            "archivo de espacio de trabajo no válido: {e}",
            "工作区文件无效：{e}",
        ),
        "gpui.noVersion" => local(
            "not a workspace file: it has no version",
            "no es un archivo de espacio de trabajo: falta la versión",
            "不是工作区文件：缺少版本号",
        ),
        "gpui.unsupportedVersion" => local(
            "workspace file version {v} is not supported. This Skiff reads version 1.",
            "versión de archivo de espacio de trabajo no compatible: {v}. Este Skiff lee la versión 1.",
            "不支持版本为 {v} 的工作区文件。此版本的 Skiff 可读取版本 1。",
        ),
        "gpui.badVersion" => local(
            "not a workspace file: version is not a number",
            "no es un archivo de espacio de trabajo: la versión no es un número",
            "不是工作区文件：版本号不是数字",
        ),
        "gpui.unknownKey" => local(
            "not a valid workspace file: unknown key {key}",
            "archivo de espacio de trabajo no válido: clave desconocida {key}",
            "工作区文件无效：未知键 {key}",
        ),
        "gpui.unknownViewKey" => local(
            "not a valid workspace file: unknown key view.{key}",
            "archivo de espacio de trabajo no válido: clave desconocida view.{key}",
            "工作区文件无效：未知键 view.{key}",
        ),
        "gpui.readPath" => local(
            "cannot read {path}: {e}",
            "no se puede leer {path}: {e}",
            "无法读取 {path}：{e}",
        ),
        "gpui.workspaceExtension" => local(
            "a workspace file ends in .{EXT}",
            "un archivo de espacio de trabajo termina en .{EXT}",
            "工作区文件以 .{EXT} 结尾",
        ),
        "gpui.savePath" => local(
            "cannot save {path}: {e}",
            "no se puede guardar {path}: {e}",
            "无法保存 {path}：{e}",
        ),
        "gpui.remoteNewer" => local(
            "{name} runs Skiff {version}. This computer runs {VERSION}. Update Skiff on this computer.",
            "{name} usa Skiff {version}. Este equipo usa {VERSION}. Actualiza Skiff en este equipo.",
            "{name} 使用 Skiff {version}。本机版本为 {VERSION}。请在本机更新 Skiff。",
        ),
        "gpui.remoteUpdate" => local(
            "Update available: Skiff {version} to {VERSION}.",
            "Actualización disponible: de Skiff {version} a {VERSION}.",
            "有可用更新：Skiff {version} 至 {VERSION}。",
        ),
        "gpui.hung" => local(
            "skiffd accepts connections but did not answer within 2s. This app cannot reach its sessions. Restarting stops it and starts a new one.",
            "skiffd acepta conexiones, pero no respondió en 2 s. Esta aplicación no puede acceder a sus sesiones. El reinicio detiene skiffd e inicia una instancia nueva.",
            "skiffd 接受连接，但未在 2 秒内响应。此应用无法访问其会话。重启会停止当前 skiffd 并启动新实例。",
        ),
        "gpui.protocol" => local(
            "skiffd {v} speaks another protocol than this app ({VERSION}). Parts of the app fail while it runs. {running}. They keep running. A restart stops them, and panes come back as shells in their folders.",
            "skiffd {v} usa un protocolo distinto al de esta aplicación ({VERSION}). Algunas funciones fallan mientras se ejecuta. {running}. Las sesiones siguen activas. El reinicio las detiene y abre un shell en la carpeta de cada panel.",
            "skiffd {v} 与此应用（{VERSION}）使用不同的协议。运行期间部分功能不可用。{running}。会话会继续运行。重启将停止这些会话，并在每个窗格的原文件夹中打开 shell。",
        ),
        "gpui.newerDaemon" => local(
            "skiffd {v} is newer than this app ({VERSION}). They speak the same protocol, so the app keeps using it.",
            "skiffd {v} es más reciente que esta aplicación ({VERSION}). Ambos usan el mismo protocolo, por lo que la aplicación sigue usando este skiffd.",
            "skiffd {v} 的版本高于此应用（{VERSION}）。两者使用相同的协议，因此应用会继续使用该版本的 skiffd。",
        ),
        _ => return None,
    })
}
