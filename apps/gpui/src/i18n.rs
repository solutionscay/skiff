//! Use the desktop catalogs directly. The running app keeps the language it
//! opened with. Settings can save a different choice for the next start.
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
            let words = serde_json::from_str(value.trim().trim_end_matches(',')).ok()?;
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
            "The skiff command is not beside this program",
            "El comando skiff no está en la carpeta de este programa",
            "此程序所在的文件夹中没有 skiff 命令",
        ),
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
        "gpui.hideSkiff" => local("Hide Skiff", "Ocultar Skiff", "隐藏 Skiff"),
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
            "El registro del monitor no está disponible",
            "监视器日志不可用",
        ),
        "gpui.watcherRecovered" => local(
            "Watcher no longer reports a failure",
            "El monitor ya no indica un fallo",
            "监视器不再报告故障",
        ),
        "gpui.watcherRunning" => local(
            "A watcher already runs",
            "Ya hay un monitor en ejecución",
            "已有监视器在运行",
        ),
        "gpui.watchers" => local("Watchers", "Monitores", "监视器"),
        "gpui.worktreeUnavailable" => local(
            "Worktree unavailable",
            "Worktree no disponible",
            "worktree 不可用",
        ),
        _ => return None,
    })
}
