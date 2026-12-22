// The Projects page: a project's plan, to-dos, folders and sessions (part of pages.rs).
use super::backend::ask;
use super::pages::{s, PageEvent, Pages};
use super::theme::{self, Heading};
use gpui::prelude::FluentBuilder as _;
use gpui::*;
use serde_json::{json, Value};

/// All sessions of a project, newest first, without the archived ones.
fn sessions(p: &Value) -> Vec<Value> {
    let l = |v: &Value| v["sessions"].as_array().cloned().unwrap_or_default();
    let mut v = l(p);
    for t in p["tracks"].as_array().into_iter().flatten() { v.extend(l(t)); }
    v.sort_by(|a, b| s(b, "modified").cmp(s(a, "modified")));
    v
}
/// What to ask for one step of the plan.
fn step_prompt(phase: &Value) -> String {
    let left: Vec<String> = phase["items"].as_array().into_iter().flatten().filter(|i| i["done"] != true).map(|i| format!("- {}", s(i, "text"))).collect();
    let list = if left.is_empty() { String::new() } else { format!("\n\nStill open:\n{}", left.join("\n")) };
    format!("Work on this step of plan.md: {}{list}\n\nTick items off in plan-tracker.md as you finish them.", s(phase, "title"))
}

impl Pages {
    pub(super) fn open_project(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.data.remove("get-project-plan");
        if let Some(id) = &id { self.get("get-project-plan", vec![json!(id)], true, cx); }
        self.project = id;
        cx.notify();
    }
    /// A change to a project's plan or to-dos, then the plan again.
    fn plan_act(&mut self, ch: &'static str, args: Vec<Value>, cx: &mut Context<Self>) {
        let job = ask(cx, ch, args);
        cx.spawn(async move |this, cx| {
            let r = job.await;
            let _ = this.update(cx, |t, cx| {
                if r["ok"].as_bool() != Some(true) { t.say(Some(s(&r, "error")).filter(|e| !e.is_empty()).unwrap_or("That did not work").to_string(), cx); }
                if let Some(id) = t.project.clone() { t.get("get-project-plan", vec![json!(id)], true, cx); }
            });
        }).detach();
    }
    fn check(id: String, done: bool) -> Stateful<Div> {
        div().id(SharedString::from(id)).flex_none().size(px(20.)).rounded(px(4.)).cursor_pointer().border_1().border_color(if done { theme::accent() } else { theme::t4() }).when(done, |d| d.bg(theme::accent())).flex().items_center().justify_center()
            .children(done.then(|| svg().path("ui/check.svg").size(px(12.)).text_color(theme::on_accent())))
    }
    fn item(&self, project: &str, kind: &'static str, i: &Value, cx: &Context<Self>) -> Div {
        let (line, done, id) = (i["line"].clone(), i["done"] == true, project.to_string());
        div().py(px(5.)).flex().items_start().gap(px(12.)).child(div().pt(px(2.)).child(Self::check(format!("{kind} {line}"), done).on_click(cx.listener(move |t, _, _, cx| t.plan_act("set-plan-item", vec![json!(id), json!(kind), line.clone(), json!(!done)], cx)))))
            .child(div().flex_1().min_w_0().when(done, |d| d.text_color(theme::t4())).child(s(i, "text").to_string()))
    }
    pub(super) fn projects(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let d = self.data.get("get-project-tree").cloned().unwrap_or_default();
        if let Some(w) = self.wait("get-project-tree", &d, "Reading") { return vec![w]; }
        let all = d["projects"].as_array().cloned().unwrap_or_default();
        if let Some(p) = self.project.as_ref().and_then(|id| all.iter().find(|p| s(p, "id") == id)) { return self.one_project(p, cx); }
        let mut v = vec![
            Self::note("A project keeps a plan, to-dos and its sessions together. Claude can read and update them.").into_any_element(),
            div().flex().gap(px(10.)).child(Self::field(&self.name).w(px(300.))).child(Self::button("add-project", "New project", true).h(px(36.)).on_click(cx.listener(|t, _, _, cx| {
                let n = t.name.read(cx).value().trim().to_string();
                if n.is_empty() { return t.say("Type a name first", cx); }
                // the folder its sessions work in: asked for right away, optional
                let job = ask(cx, "browse-folder", vec![]);
                cx.spawn(async move |this, cx| {
                    let folders: Vec<Value> = job.await.as_str().map(|d| json!({ "path": d, "mode": "in-place" })).into_iter().collect();
                    let _ = this.update(cx, |t, cx| t.act("project".into(), "create-project", vec![json!({ "name": n, "folders": folders })], "Project created", cx));
                }).detach();
            }))).into_any_element(),
        ];
        if all.is_empty() { v.push(Self::note("No projects yet.").into_any_element()); }
        for p in &all {
            let id = s(p, "id").to_string();
            let n = p["sessionCount"].as_u64().unwrap_or(0);
            v.push(Self::row(s(p, "name").into(), if s(p, "status") == "done" { "Done".into() } else { format!("{n} session{}", if n == 1 { "" } else { "s" }) }, s(p, "root").into(), vec![Self::button(SharedString::from(id.clone()), "Open", false).on_click(cx.listener(move |t, _, _, cx| t.open_project(Some(id.clone()), cx))).into_any_element()]).into_any_element());
        }
        v
    }
    fn one_project(&mut self, p: &Value, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let id = s(p, "id").to_string();
        let done = s(p, "status") == "done";
        let dir = Some(s(p, "defaultCwd")).filter(|d| !d.is_empty()).unwrap_or(s(p, "root")).to_string();
        let start = |bid: String, label: &str, strong: bool, text: String, cx: &mut Context<Self>| { let (id, dir) = (id.clone(), dir.clone()); Self::button(SharedString::from(bid), label, strong).on_click(cx.listener(move |_, _, _, cx| cx.emit(PageEvent::Start { dir: dir.clone(), project: id.clone(), text: text.clone() }))) };
        let rm = format!("del {id}");
        let notes = std::path::Path::new(s(p, "root")).join("CLAUDE.md").to_string_lossy().into_owned();
        let (i1, i2, i3, root, rm2) = (id.clone(), id.clone(), id.clone(), s(p, "root").to_string(), rm.clone());
        let mut v = vec![div().pb(px(6.)).flex().items_center().gap(px(8.)).child(Self::button("all-projects", "All projects", false).on_click(cx.listener(|t, _, _, cx| t.open_project(None, cx))))
            .child(div().flex_1().min_w_0().truncate().heading(px(22.)).text_color(theme::t1()).child(theme::up(s(p, "name"))))
            .child(start("start-here".into(), "New session", true, String::new(), cx))
            .child(Self::button("project-notes", "Notes", false).on_click(cx.listener(move |t, _, window, cx| t.edit_file(notes.clone(), "Notes for Claude".into(), false, window, cx))))
            .child(Self::button("project-dir", "Open folder", false).on_click(cx.listener(move |_, _, _, cx| ask(cx, "open-path", vec![json!(root)]).detach())))
            .child(Self::button("project-done", if done { "Reopen" } else { "Mark done" }, false).on_click(cx.listener(move |t, _, _, cx| t.act("project".into(), "update-project", vec![json!(i1), json!({ "status": if done { "active" } else { "done" } })], if done { "Reopened" } else { "Marked done" }, cx))))
            .child(Self::button("project-del", if self.is_armed(&rm) { "Remove it?" } else { "Remove" }, false).on_click(cx.listener(move |t, _, _, cx| if t.sure(&rm2, cx) { t.project = None; t.act("project".into(), "delete-project", vec![json!(i2)], "Project removed. Its folder and chats are still there", cx) }))).into_any_element()];
        let plan = self.data.get("get-project-plan").cloned().unwrap_or_default();
        let phases = plan["plan"]["phases"].as_array().cloned().unwrap_or_default();
        v.push(Self::group(&if phases.is_empty() { "Plan".to_string() } else { format!("Plan · {} of {} done", plan["plan"]["done"], plan["plan"]["total"]) }).into_any_element());
        if phases.is_empty() { v.push(div().flex().items_center().gap(px(14.)).child(Self::note("No plan yet. Claude writes one into plan.md and keeps the steps ticked off.").flex_1()).child(start("write-plan".into(), "Ask Claude for a plan", false, "Let's plan this project. Ask me what you need to know, then write plan.md and keep its steps in plan-tracker.md as \"## Phase 1: …\" headings with \"- [ ]\" items.".into(), cx)).into_any_element()); }
        for (n, ph) in phases.iter().enumerate() {
            let single = ph["single"] == true;
            let row = if single { self.item(&id, "plan", &json!({ "line": ph["line"], "done": ph["done"], "text": ph["title"] }), cx).flex_1() } else { div().flex_1().font_weight(FontWeight::SEMIBOLD).text_color(if ph["done"] == true { theme::t4() } else { theme::t1() }).child(s(ph, "title").to_string()) };
            v.push(div().py(px(6.)).flex().items_center().gap(px(12.)).child(row).children((ph["done"] != true).then(|| start(format!("phase {n}"), "Start", false, step_prompt(ph), cx))).into_any_element());
            for i in ph["items"].as_array().into_iter().flatten() { v.push(self.item(&id, "plan", i, cx).pl(px(16.)).into_any_element()); }
        }
        let todos = plan["todos"].as_array().cloned().unwrap_or_default();
        v.push(Self::group(&format!("To-dos · {} open", todos.iter().filter(|t| t["done"] != true).count())).into_any_element());
        v.push(div().flex().gap(px(10.)).child(Self::field(&self.value).flex_1()).child(Self::button("add-todo", "Add", false).h(px(36.)).on_click(cx.listener(move |t, _, window, cx| {
            let text = t.value.read(cx).value().trim().to_string();
            if text.is_empty() { return; }
            t.value.update(cx, |i, cx| i.set_value("", window, cx));
            t.plan_act("append-plan-item", vec![json!(i3), json!("todos"), json!(text)], cx);
        }))).into_any_element());
        for t in todos.iter().filter(|t| t["done"] != true).chain(todos.iter().filter(|t| t["done"] == true).take(20)) { v.push(self.item(&id, "todos", t, cx).into_any_element()); }
        let ss = sessions(p);
        v.push(Self::group(&format!("Sessions · {}", ss.len())).into_any_element());
        if ss.is_empty() { v.push(Self::note("Sessions you start here show up in this list.").into_any_element()); }
        for x in ss.iter().take(40) {
            let sid = s(x, "sessionId").to_string();
            v.push(Self::row(super::app::title_of(x), String::new(), String::new(), vec![Self::button(SharedString::from(sid.clone()), "Open", false).on_click(cx.listener(move |_, _, _, cx| cx.emit(PageEvent::Session(sid.clone())))).into_any_element()]).into_any_element());
        }
        v.push(Self::group("Folders").into_any_element());
        let i4 = id.clone();
        for f in p["folders"].as_array().into_iter().flatten() {
            let (path, key) = (s(f, "path").to_string(), format!("fold {}", s(f, "path")));
            let (id, k2) = (id.clone(), key.clone());
            v.push(Self::row(path.clone(), s(f, "branch").into(), String::new(), vec![Self::button(SharedString::from(key.clone()), if self.is_armed(&key) { "Take it out?" } else { "Take out" }, false).on_click(cx.listener(move |t, _, _, cx| if t.sure(&k2, cx) { t.act("project".into(), "detach-project-folder", vec![json!(id), json!(path), json!({})], "Taken out. The folder itself is untouched", cx) })).into_any_element()]).into_any_element());
        }
        v.push(div().pt(px(10.)).flex().child(Self::button("add-folder", "Add a folder", false).on_click(cx.listener(move |_, _, _, cx| {
            let (id, job) = (i4.clone(), ask(cx, "browse-folder", vec![]));
            cx.spawn(async move |this, cx| {
                let Some(dir) = job.await.as_str().map(String::from) else { return };
                let _ = this.update(cx, |t, cx| t.act("project".into(), "attach-project-folder", vec![json!(id), json!({ "path": dir, "mode": "in-place" })], "Folder added", cx));
            }).detach();
        }))).into_any_element());
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test; // gpui has a macro of the same name
    #[test]
    fn steps_and_sessions() {
        let p = step_prompt(&json!({ "title": "Phase 1", "items": [{ "text": "a", "done": true }, { "text": "b", "done": false }] }));
        assert!(p.contains("Phase 1") && p.contains("- b") && !p.contains("- a"));
        let l = sessions(&json!({ "sessions": [{ "modified": "2026-01-01" }], "tracks": [{ "sessions": [{ "modified": "2026-02-01" }] }] }));
        assert_eq!(s(&l[0], "modified"), "2026-02-01");
    }
}
