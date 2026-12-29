// Icons and fonts built into the program. Generated from assets/ once; add new files here by hand.
use gpui::{AssetSource, Result, SharedString};
use std::borrow::Cow;

pub struct Assets;
fn own(path: &str) -> Option<&'static [u8]> {
    Some(match path {
        "ui/word-files.svg" => include_bytes!("../../assets/icons-ui/word-files.svg"),
        "ui/word-skills.svg" => include_bytes!("../../assets/icons-ui/word-skills.svg"),
        "ui/word-commands.svg" => include_bytes!("../../assets/icons-ui/word-commands.svg"),
        "ui/word-agents.svg" => include_bytes!("../../assets/icons-ui/word-agents.svg"),
        "ui/word-plugins.svg" => include_bytes!("../../assets/icons-ui/word-plugins.svg"),
        "ui/word-mcps.svg" => include_bytes!("../../assets/icons-ui/word-mcps.svg"),
        "ui/word-artifacts.svg" => include_bytes!("../../assets/icons-ui/word-artifacts.svg"),
        "ui/agent-amp.svg" => include_bytes!("../../assets/icons-ui/agent-amp.svg"),
        "ui/agent-antigravity.svg" => include_bytes!("../../assets/icons-ui/agent-antigravity.svg"),
        "ui/agent-claude.svg" => include_bytes!("../../assets/icons-ui/agent-claude.svg"),
        "ui/agent-codex.svg" => include_bytes!("../../assets/icons-ui/agent-codex.svg"),
        "ui/agent-copilot.svg" => include_bytes!("../../assets/icons-ui/agent-copilot.svg"),
        "ui/agent-cursor.svg" => include_bytes!("../../assets/icons-ui/agent-cursor.svg"),
        "ui/agent-gemini.svg" => include_bytes!("../../assets/icons-ui/agent-gemini.svg"),
        "ui/agent-kiro.svg" => include_bytes!("../../assets/icons-ui/agent-kiro.svg"),
        "ui/agent-opencode.svg" => include_bytes!("../../assets/icons-ui/agent-opencode.svg"),
        "ui/agent.svg" => include_bytes!("../../assets/icons-ui/agent.svg"),
        "ui/archive.svg" => include_bytes!("../../assets/icons-ui/archive.svg"),
        "ui/back.svg" => include_bytes!("../../assets/icons-ui/back.svg"),
        "ui/check.svg" => include_bytes!("../../assets/icons-ui/check.svg"),
        "ui/chev.svg" => include_bytes!("../../assets/icons-ui/chev.svg"),
        "ui/close.svg" => include_bytes!("../../assets/icons-ui/close.svg"),
        "ui/copy.svg" => include_bytes!("../../assets/icons-ui/copy.svg"),
        "ui/dia.svg" => include_bytes!("../../assets/icons-ui/dia.svg"),
        "ui/diao.svg" => include_bytes!("../../assets/icons-ui/diao.svg"),
        "ui/dot.svg" => include_bytes!("../../assets/icons-ui/dot.svg"),
        "ui/dots.svg" => include_bytes!("../../assets/icons-ui/dots.svg"),
        "ui/down.svg" => include_bytes!("../../assets/icons-ui/down.svg"),
        "ui/edit.svg" => include_bytes!("../../assets/icons-ui/edit.svg"),
        "ui/eye.svg" => include_bytes!("../../assets/icons-ui/eye.svg"),
        "ui/chat.svg" => include_bytes!("../../assets/icons-ui/chat.svg"),
        "ui/file.svg" => include_bytes!("../../assets/icons-ui/file.svg"),
        "ui/newfile.svg" => include_bytes!("../../assets/icons-ui/newfile.svg"),
        "ui/newfolder.svg" => include_bytes!("../../assets/icons-ui/newfolder.svg"),
        "ui/collapse.svg" => include_bytes!("../../assets/icons-ui/collapse.svg"),
        "ui/cmd.svg" => include_bytes!("../../assets/icons-ui/cmd.svg"),
        "ui/rewind.svg" => include_bytes!("../../assets/icons-ui/rewind.svg"),
        "ui/refresh.svg" => include_bytes!("../../assets/icons-ui/refresh.svg"),
        "ui/find.svg" => include_bytes!("../../assets/icons-ui/find.svg"),
        "ui/folder.svg" => include_bytes!("../../assets/icons-ui/folder.svg"),
        "ui/gear.svg" => include_bytes!("../../assets/icons-ui/gear.svg"),
        "ui/hook.svg" => include_bytes!("../../assets/icons-ui/hook.svg"),
        "ui/kit.svg" => include_bytes!("../../assets/icons-ui/kit.svg"),
        "ui/link.svg" => include_bytes!("../../assets/icons-ui/link.svg"),
        "ui/mark.svg" => include_bytes!("../../assets/icons-ui/mark.svg"),
        "ui/max.svg" => include_bytes!("../../assets/icons-ui/max.svg"),
        "ui/min.svg" => include_bytes!("../../assets/icons-ui/min.svg"),
        "ui/open.svg" => include_bytes!("../../assets/icons-ui/open.svg"),
        "ui/pin.svg" => include_bytes!("../../assets/icons-ui/pin.svg"),
        "ui/pinOn.svg" => include_bytes!("../../assets/icons-ui/pinOn.svg"),
        "ui/plan.svg" => include_bytes!("../../assets/icons-ui/plan.svg"),
        "ui/play.svg" => include_bytes!("../../assets/icons-ui/play.svg"),
        "ui/pause.svg" => include_bytes!("../../assets/icons-ui/pause.svg"),
        "ui/sound.svg" => include_bytes!("../../assets/icons-ui/sound.svg"),
        "ui/mute.svg" => include_bytes!("../../assets/icons-ui/mute.svg"),
        "ui/grow.svg" => include_bytes!("../../assets/icons-ui/grow.svg"),
        "ui/plug.svg" => include_bytes!("../../assets/icons-ui/plug.svg"),
        "ui/plus.svg" => include_bytes!("../../assets/icons-ui/plus.svg"),
        "ui/plusS.svg" => include_bytes!("../../assets/icons-ui/plusS.svg"),
        "ui/remote.svg" => include_bytes!("../../assets/icons-ui/remote.svg"),
        "ui/restart.svg" => include_bytes!("../../assets/icons-ui/restart.svg"),
        "ui/send.svg" => include_bytes!("../../assets/icons-ui/send.svg"),
        "ui/set.svg" => include_bytes!("../../assets/icons-ui/set.svg"),
        "ui/stats.svg" => include_bytes!("../../assets/icons-ui/stats.svg"),
        "ui/stop.svg" => include_bytes!("../../assets/icons-ui/stop.svg"),
        "ui/tool.svg" => include_bytes!("../../assets/icons-ui/tool.svg"),
        "ui/trash.svg" => include_bytes!("../../assets/icons-ui/trash.svg"),
        "ui/x.svg" => include_bytes!("../../assets/icons-ui/x.svg"),
        "ui/restore.svg" => include_bytes!("../../assets/icons-ui/restore.svg"),
        _ => return None,
    })
}
impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(b) = own(path) {
            return Ok(Some(Cow::Borrowed(b)));
        }
        gpui_kit_assets::Assets.load(path)
    }
    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        gpui_kit_assets::Assets.list(path)
    }
}

pub fn fonts() -> Vec<Cow<'static, [u8]>> {
    vec![
        Cow::Borrowed(include_bytes!("../../assets/fonts/Barlow-400.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../../assets/fonts/Barlow-500.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../../assets/fonts/Barlow-600.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../../assets/fonts/Barlow-800.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../../assets/fonts/BarlowCondensed-500.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../../assets/fonts/BarlowCondensed-600.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../../assets/fonts/BarlowCondensed-700.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../../assets/fonts/BarlowCondensed-700i.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../../assets/fonts/BarlowCondensed-800i.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../../assets/fonts/BarlowCondensed-900i.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../../assets/fonts/Geist.ttf").as_slice()),
        // the terminal's; only Windows 11 brings it
        Cow::Borrowed(include_bytes!("../../assets/fonts/CascadiaMono.ttf").as_slice()),
    ]
}
