//! Everything drawn on screen. Pages read `Core` and push intents (`Nav`, confirmations) into
//! [`Ctx`]; `App` applies them after the frame.

pub mod containers;
pub mod detail;
pub mod home;
pub mod icons;
pub mod inspect;
pub mod logs_view;
pub mod offline;
pub mod resources;
pub mod system;
pub mod terminal_view;
pub mod theme;
pub mod widgets;

use crate::core::Core;
use crate::model::{ContainerAction, PruneKind};
use crate::store::Settings;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Home,
    Containers,
    Images,
    Volumes,
    Networks,
    System,
}

impl Page {
    pub const ALL: [Page; 6] = [
        Page::Home,
        Page::Containers,
        Page::Images,
        Page::Volumes,
        Page::Networks,
        Page::System,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Page::Home => "Home",
            Page::Containers => "Containers",
            Page::Images => "Images",
            Page::Volumes => "Volumes",
            Page::Networks => "Networks",
            Page::System => "System",
        }
    }

    pub fn icon(self) -> icons::Icon {
        match self {
            Page::Home => icons::Icon::Home,
            Page::Containers => icons::Icon::Box,
            Page::Images => icons::Icon::Layers,
            Page::Volumes => icons::Icon::Cylinder,
            Page::Networks => icons::Icon::Network,
            Page::System => icons::Icon::Sliders,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DetailTab {
    #[default]
    Overview,
    Logs,
    Terminal,
    Inspect,
}

impl DetailTab {
    pub const ALL: [DetailTab; 4] = [
        DetailTab::Overview,
        DetailTab::Logs,
        DetailTab::Terminal,
        DetailTab::Inspect,
    ];

    pub fn title(self) -> &'static str {
        match self {
            DetailTab::Overview => "Overview",
            DetailTab::Logs => "Logs",
            DetailTab::Terminal => "Terminal",
            DetailTab::Inspect => "Inspect",
        }
    }
}

/// Navigation intents from a page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Nav {
    Page(Page),
    Container { id: String, tab: DetailTab },
    CloseDetail,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfirmAction {
    Containers(Vec<String>, ContainerAction),
    RemoveImage { id: String, force: bool },
    RemoveVolume(String),
    RemoveNetwork { id: String, name: String },
    Prune(PruneKind),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Confirm {
    pub title: String,
    pub body: String,
    pub button: String,
    pub action: ConfirmAction,
}

/// What a page may touch.
pub struct Ctx<'a> {
    pub core: &'a mut Core,
    pub settings: &'a Settings,
    pub confirm: &'a mut Option<Confirm>,
    pub nav: &'a mut Vec<Nav>,
    /// Ctrl+F was pressed this frame.
    pub focus_search: bool,
    /// Accepting keyboard shortcuts (false while a text field or the terminal has focus).
    pub shortcuts: bool,
}

pub fn container_confirm(core: &Core, ids: Vec<String>, action: ContainerAction) -> Confirm {
    let names: Vec<&str> = ids
        .iter()
        .filter_map(|id| {
            core.containers
                .iter()
                .find(|c| &c.id == id)
                .map(|c| c.name.as_str())
        })
        .collect();
    let what = if names.len() == 1 {
        format!("container {}", names[0])
    } else {
        format!("{} containers", ids.len())
    };
    let verb = action.verb();
    let (title, body, button) = match action {
        ContainerAction::Remove { .. } => (
            format!("Delete {what}?"),
            "The container and its writable layer are removed. Volumes are kept. This cannot be undone.".to_string(),
            "Delete".to_string(),
        ),
        ContainerAction::Kill => (
            format!("Kill {what}?"),
            "The main process receives SIGKILL immediately, with no chance to shut down cleanly.".to_string(),
            "Kill".to_string(),
        ),
        _ => (
            format!("{} {what}?", capitalize(verb)),
            String::new(),
            capitalize(verb),
        ),
    };
    Confirm {
        title,
        body,
        button,
        action: ConfirmAction::Containers(ids, action),
    }
}

pub fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}
