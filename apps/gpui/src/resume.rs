//! Restored shells. The saved title is a search hint, never a conversation id.
use std::{cell::Cell, path::{Path, PathBuf}, rc::Rc, sync::atomic::{AtomicU64, Ordering}};

use gpui::{AnyElement, Bounds, Context, IntoElement, InteractiveElement, MouseButton,
    ParentElement, Pixels, Point, SharedString, Styled, canvas, point, px};
use skiff_core::{protocol::InputOrigin, session::{SessionInfo, SessionState}};

use crate::{Keys, Workspace, i18n::{fill, tr}, icons, mission::{clock_time, now_ms},
    project::branch_name, ui::{Act, Entry, item}, worktrees};

#[derive(Clone, PartialEq)]
pub struct Offer {
    route: u64,
    id: String,
    start: u64,
    cwd: PathBuf,
    agent: String,
    title: String,
}

#[derive(Clone, PartialEq)]
pub enum Pick {
    Line(Offer, String),
    More(Offer),
    Loading(u64),
}

pub fn offer(s: &SessionInfo, route: u64) -> Option<Offer> {
    let was = s.resume.as_ref()?;
    if s.state == SessionState::Done || icons::agent_kind(s) != "shell"
        || !matches!(was.agent.as_str(), "claude" | "codex" | "pi" | "gemini" | "hermes" | "opencode" | "grok")
    {
        return None;
    }
    let title = was.title.as_deref().unwrap_or_default()
        .trim_start_matches(|c: char| !c.is_alphanumeric()).trim();
    let title = match title.to_lowercase().as_str() {
        "claude" | "claude code" | "codex" | "openai codex" | "opencode" | "gemini"
        | "gemini cli" | "antigravity" | "agy" | "grok" | "grok build" | "hermes"
        | "hermes agent" | "pi" => "",
        _ => title,
    };
    Some(Offer { route, id: s.id.clone(), start: s.started_at, cwd: s.cwd.clone(),
        agent: was.agent.clone(), title: title.into() })
}

impl Offer {
    pub fn label(&self) -> String {
        fill(tr(if self.title.is_empty() { "pane.was" } else { "pane.wasTitle" }),
            &[("agent", &self.agent), ("title", &self.title)])
    }

    fn current(&self, view: &Workspace) -> bool {
        !view.hosts.down && !view.daemon_blocks_input() && view.connection.selection_allowed(view.remote(),
            skiff_host_api::Capability::session_terminal())
            && view.find(&self.id).and_then(|i| offer(&view.screens[i].info, view.hosts.generation))
                .as_ref() == Some(self)
    }
}

fn quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

impl Workspace {
    pub fn resume_button(&self, target: Offer, cx: &Context<Self>) -> AnyElement {
        let bounds = Rc::new(Cell::new(Bounds::<Pixels>::default()));
        let anchor = bounds.clone();
        let tip = fill(tr("pane.resumeTip"), &[("agent", &target.agent)]);
        let button = self.std_btn(SharedString::from(format!("resume:{}", target.id)))
            .relative().h(px(24.)).px(px(10.)).mr(px(8.)).text_size(px(12.))
            .child(canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {}).absolute().inset_0())
            .child(tr("pane.resume"));
        self.tip(button, tip)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                if !target.current(this) { return; }
                let edge = anchor.get().bottom_right();
                if this.active.as_ref() != Some(&target.id) {
                    this.select(&target.id);
                    this.current = Some(format!("session:{}", target.id));
                    this.keys = Keys::Terminal;
                }
                window.focus(&this.focus, cx);
                this.resume_pane(target.clone(), point((edge.x - px(320.)).max(px(8.)), edge.y), 8, cx);
                cx.notify();
            })).into_any_element()
    }

    pub fn resume_pick(&mut self, pick: Pick, at: Point<Pixels>, cx: &mut Context<Self>) {
        match pick {
            Pick::More(o) => self.resume_pane(o, at, 50, cx),
            Pick::Line(o, line) => self.resume_line(o, line, cx),
            Pick::Loading(_) => {}
        }
    }

    fn resume_line(&mut self, o: Offer, line: String, cx: &mut Context<Self>) {
        if !o.current(self) { return; }
        let agent = o.agent.clone();
        let remote = self.remote();
        let data = self.connection.data.clone();
        let client = self.connection.client.clone();
        let flags = self.rt.spawn(async move {
            if remote {
                let data = data?;
                let (agents, _) = skiff_client::host::data::agent_config(&data).await.ok()?;
                return agents.into_iter().find(|a| a.id == agent).map(|a| a.cache_flags);
            }
            let agents = client.list_agents().await.ok()?;
            let cfg = skiff_core::config::load().unwrap_or_default();
            agents.iter().find(|a| a.id == agent).map(|a| skiff_client::cache::flags_typed(&cfg, a))
        });
        cx.spawn(async move |this, cx| {
            let flags = flags.await.ok().flatten().unwrap_or_default();
            let _ = this.update(cx, |view, cx| {
                if o.current(view) && let Err(e) = view.connection.client.input_now(
                    &o.id, format!("{line}{flags}\r").into_bytes(), false, InputOrigin::Program)
                {
                    view.error = Some(e.to_string());
                    cx.notify();
                }
            });
        }).detach();
    }

    fn resume_pane(&mut self, o: Offer, at: Point<Pixels>, n: usize, cx: &mut Context<Self>) {
        if !o.current(self) { return; }
        let cmd = self.agents.iter().flatten().find(|a| a.id == o.agent)
            .map(|a| a.command.as_str()).filter(|c| !c.is_empty())
            .unwrap_or(if o.agent == "gemini" { "agy" } else { &o.agent }).to_owned();
        let mut words = cmd.split_whitespace();
        let program = words.next().unwrap_or_default().to_owned();
        let line = match o.agent.as_str() {
            "claude" if !o.title.is_empty() => Some(format!("{cmd} --resume {}", quote(&o.title))),
            "claude" | "pi" => Some(format!("{cmd} --resume")),
            "codex" => Some([program.as_str(), "resume"].into_iter().chain(words).collect::<Vec<_>>().join(" ")),
            _ => None,
        };
        if let Some(line) = line { return self.resume_line(o, line, cx); }
        let Some(i) = self.find(&o.id) else { return; };
        let place = self.session_place(&self.screens[i].info);
        let folder = place.map(|p| branch_name(worktrees(&self.projects[p.project])[p.worktree]))
            .unwrap_or_else(|| crate::base_name(&o.cwd));
        let pc = self.project_color(place.map(|p| &self.projects[p.project]));
        let title = fill(tr("resume.recentIn"), &[("agent", &o.agent), ("where", &folder)]);
        if matches!(o.agent.as_str(), "gemini" | "hermes") {
            if let Some(line) = skiff_client::skipper::continue_line(&o.agent, &cmd) {
                let mut row = item("schedule-refresh-cw", tr("resume.continueLatest"), None,
                    Act::Resume(Box::new(Pick::Line(o, line.clone()))));
                row.hint = line;
                self.open_ctx(title, vec![Entry::Item(row)], at, pc);
            }
            return;
        }
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let ticket = NEXT.fetch_add(1, Ordering::Relaxed);
        let marker = Act::Resume(Box::new(Pick::Loading(ticket)));
        let disabled = |key| {
            let mut row = item("", tr(key), None, marker.clone());
            row.icon = None;
            row.disabled = true;
            Entry::Item(row)
        };
        self.open_ctx(title.clone(), vec![disabled("resume.loading")], at, pc);
        let client = self.connection.client.clone();
        let cwd = o.cwd.clone();
        let json = o.agent == "opencode";
        let read = self.rt.spawn(async move {
            let mut args = vec![program];
            let flags: &[&str] = if json { &["session", "list", "--format", "json", "-n"] }
                else { &["sessions", "list", "-n"] };
            args.extend(flags.iter().map(|s| s.to_string()));
            args.push(n.to_string());
            let out = client.list_agent_sessions(args, cwd.clone()).await?;
            recent(&out, &cwd, json)
        });
        cx.spawn(async move |this, cx| {
            let result = read.await.map_err(anyhow::Error::from).and_then(|r| r);
            let _ = this.update(cx, |view, cx| {
                if !matches!(view.ctx.as_ref().and_then(|m| m.entries.first()),
                    Some(Entry::Item(i)) if i.act == marker) { return; }
                view.ctx = None;
                cx.notify();
                if !o.current(view) { return; }
                let rows = match result {
                    Ok(rows) => rows,
                    Err(e) => { view.error = Some(e.to_string()); return; }
                };
                let mut entries = Vec::new();
                for (id, name, when) in rows {
                    let flag = if json { "-s" } else { "--resume" };
                    let line = format!("{cmd} {flag} {}", quote(&id));
                    let mut row = item("", &name, None, Act::Resume(Box::new(Pick::Line(o.clone(), line))));
                    row.icon = None;
                    row.hint = if name == o.title { fill(tr("resume.lastTitle"), &[("when", &when)]) } else { when };
                    entries.push(Entry::Item(row));
                }
                if entries.is_empty() {
                    let mut row = item("", tr("resume.none"), None, marker);
                    row.icon = None;
                    row.disabled = true;
                    entries.push(Entry::Item(row));
                } else if entries.len() >= n && n < 50 {
                    let mut row = item("", tr("resume.showMore"), None, Act::Resume(Box::new(Pick::More(o))));
                    row.icon = None;
                    entries.push(Entry::Item(row));
                }
                view.open_ctx(title, entries, at, pc);
            });
        }).detach();
    }
}

fn recent(out: &str, cwd: &Path, json: bool) -> anyhow::Result<Vec<(String, String, String)>> {
    if json {
        let rows: Vec<serde_json::Value> = serde_json::from_str(out)?;
        return Ok(rows.into_iter().filter_map(|r| {
            if let Some(dir) = r["directory"].as_str().filter(|d| !d.is_empty())
                && Path::new(dir) != cwd { return None; }
            Some((r["id"].as_str()?.into(), r["title"].as_str().filter(|s| !s.is_empty())
                .unwrap_or(tr("resume.noTitle")).into(), r["updated"].as_u64().map(when).unwrap_or_default()))
        }).collect());
    }
    Ok(out.lines().filter_map(|line| {
        let (id, mut rest) = line.split_once(char::is_whitespace)?;
        if id.len() != 36 || !id.bytes().all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f' | b'-')) { return None; }
        let mut day = "";
        for i in 0..3 {
            let (word, tail) = rest.trim_start().split_once(char::is_whitespace)?;
            if i == 1 { day = word; }
            rest = tail;
        }
        let hex = id.replace('-', "");
        let time = if hex.len() == 32 && hex.as_bytes()[12] == b'7' {
            when(u64::from_str_radix(&hex[..12], 16).ok()?)
        } else { day.into() };
        Some((id.into(), rest.trim_start().into(), time))
    }).collect())
}

fn when(ms: u64) -> String {
    let local = |ms| {
        let secs = (ms / 1000) as libc::time_t;
        // SAFETY: localtime_r writes to the supplied tm.
        unsafe {
            let mut tm = std::mem::zeroed::<libc::tm>();
            libc::localtime_r(&secs, &mut tm);
            tm
        }
    };
    let at = local(ms);
    let now = local(now_ms());
    let time = clock_time(ms);
    let day = |t: libc::tm| {
        let y = t.tm_year as i64 + 1899;
        y * 365 + y / 4 - y / 100 + y / 400 + t.tm_yday as i64
    };
    match day(now) - day(at) {
        0 => time,
        1 => fill(tr("time.yesterday"), &[("time", &time)]),
        _ => {
            let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
            format!("{} {}, {time}", month[at.tm_mon as usize], at.tm_mday)
        }
    }
}
