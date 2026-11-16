use crate::path_list::PathList;

/// A project that was open when ed last quit.
#[derive(Debug, PartialEq, Clone)]
pub struct SessionWorkspace {
    pub paths: PathList,
}

/// The docks' layout, carried over when switching worktrees.
#[derive(Debug, PartialEq, Clone, Default)]
pub struct DockStructure {
    pub left: DockData,
    pub right: DockData,
    pub bottom: DockData,
}

#[derive(Debug, PartialEq, Clone, Default)]
pub struct DockData {
    pub visible: bool,
    pub active_panel: Option<String>,
    pub zoom: bool,
}
