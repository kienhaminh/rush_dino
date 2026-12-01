//! What the desktop Space pages hold while the app runs: which Space page is open and each
//! page's loaded data (docs/features/desktop-app.md, Desktop app Spaces). The views load it; the
//! screenshot harness seeds it.

use super::space_build::{
    BackgroundProcess, BackgroundProcessLine, BuildFileContent, BuildFileDiff, BuildFileTree,
    BuildGitStatus, BuildRepo, BuildSession, BuildSessionDetail, ThreadMessages,
};

/// The Space ids that have a desktop page.
pub const DESKTOP_SPACE_PAGES: [&str; 4] = ["build", "research", "office", "design"];

/// Whether a Space page can show its workspace: the Space must be installed and on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpaceGate {
    /// The Spaces list has not been read yet.
    Unknown,
    NotInstalled,
    Off,
    Ready,
}

impl SpaceGate {
    /// The page shows its workspace (or its loading state) rather than Install / Turn on.
    pub fn open(self) -> bool {
        matches!(self, Self::Ready | Self::Unknown)
    }
}

/// `loaded` says the Spaces list has been read: an empty read list means nothing is installed.
pub fn space_gate(space_id: &str, spaces: &[super::spaces::SpaceView], loaded: bool) -> SpaceGate {
    if !loaded {
        return SpaceGate::Unknown;
    }
    match spaces.iter().find(|s| s.id == space_id) {
        Some(s) if s.installed && s.enabled => SpaceGate::Ready,
        Some(s) if s.installed => SpaceGate::Off,
        _ => SpaceGate::NotInstalled,
    }
}

pub fn has_desktop_page(space_id: &str) -> bool {
    DESKTOP_SPACE_PAGES.contains(&space_id)
}

#[derive(Debug, Clone, Default)]
pub struct SpacePages {
    /// The Space page shown in the Spaces section; `None` shows the Spaces catalog.
    pub active: Option<String>,
    /// Whether `AppState::spaces` holds a read answer, so an empty list means none installed.
    pub spaces_loaded: bool,
    pub build: BuildPageData,
    pub research: super::space_research::ResearchPageData,
    pub office: super::space_office::OfficePageData,
    pub design: super::space_design::DesignPageData,
}

/// What the Build page shows in the center: a session's thread, or the new session screen with
/// the project it will start in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuildSelection {
    Session(String),
    New { project_id: Option<String> },
}

impl SpacePages {
    /// A gate installed or turned on a Space: errors from before it went away are stale.
    pub fn space_turned_on(&mut self) {
        self.build.action_error = None;
        self.research.action_error = None;
        self.office.action_error = None;
        self.office.ask_error = None;
        self.design.send_error = None;
        self.design.register_error = None;
    }
}

impl super::space_research::ResearchPageData {
    pub fn send_finished(&mut self, error: Option<String>) {
        finish_send(&mut self.busy, &mut self.action_error, &mut self.sent, error);
    }
}

impl super::space_office::OfficePageData {
    /// A question to Dino finished; its error belongs to Dino's panel, not the page.
    pub fn send_finished(&mut self, error: Option<String>) {
        finish_send(&mut self.busy, &mut self.ask_error, &mut self.sent, error);
    }
}

impl Default for BuildSelection {
    fn default() -> Self {
        Self::New { project_id: None }
    }
}

/// One read the page makes, with its answer or its error.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Load<T> {
    #[default]
    Idle,
    Loading,
    Ready(T),
    Failed(String),
}

impl<T> Load<T> {
    pub fn ready(&self) -> Option<&T> {
        match self {
            Self::Ready(value) => Some(value),
            _ => None,
        }
    }
}

/// Counts the sends the server accepted, so a page's composer empties only then: a failed send
/// keeps its text (docs/features/desktop-app.md).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SentCount(u64);

impl SentCount {
    pub fn accepted(&mut self) {
        self.0 += 1;
    }

    /// True once for each send accepted since `seen`, which it then catches up.
    pub fn clear_composer(&self, seen: &mut SentCount) -> bool {
        let fresh = *seen != *self;
        *seen = *self;
        fresh
    }
}

/// Ends a send: an error stays above the composer, an accepted send counts.
fn finish_send(busy: &mut bool, action_error: &mut Option<String>, sent: &mut SentCount, error: Option<String>) {
    *busy = false;
    match error {
        Some(error) => *action_error = Some(error),
        None => sent.accepted(),
    }
}

#[derive(Debug, Clone, Default)]
pub struct BuildPageData {
    pub loaded: bool,
    pub error: Option<String>,
    pub repos: Vec<BuildRepo>,
    pub sessions: Vec<BuildSession>,
    pub selection: BuildSelection,
    /// Whether the operator chose the new session screen; otherwise the newest session opens.
    pub chose_new: bool,
    pub detail: Option<BuildSessionDetail>,
    pub thread: ThreadMessages,
    pub git: Load<BuildGitStatus>,
    pub disk: Option<u64>,
    /// The Overview's Running, progress and threads; `None` until the route answers.
    pub overview: Option<super::space_build::BuildOverview>,
    pub tree: Load<BuildFileTree>,
    pub file: Load<BuildFileContent>,
    pub diff: Load<BuildFileDiff>,
    pub processes: Load<Vec<BackgroundProcess>>,
    pub log_lines: Vec<BackgroundProcessLine>,
    pub log_next: Option<u64>,
    /// A send, create or other write in flight.
    pub busy: bool,
    /// The last write's error, shown above the composer.
    pub action_error: Option<String>,
    /// A create the server refused until the operator reviews the project's `.git`.
    pub review_pending: Option<PendingCreate>,
    /// A delete the server refused because the worktree has unsaved work.
    pub force_delete: Option<String>,
    pub sent: SentCount,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingCreate {
    pub repo_id: String,
    pub title: String,
    pub message: String,
}

impl BuildPageData {
    /// The operator changed the composer: a send error about the old text no longer applies.
    pub fn composer_edited(&mut self) {
        self.action_error = None;
    }

    pub fn send_finished(&mut self, error: Option<String>) {
        finish_send(&mut self.busy, &mut self.action_error, &mut self.sent, error);
    }

    pub fn open_session_id(&self) -> Option<&str> {
        match &self.selection {
            BuildSelection::Session(id) => Some(id),
            BuildSelection::New { .. } => None,
        }
    }

    pub fn open_session(&self) -> Option<&BuildSession> {
        let id = self.open_session_id()?;
        self.detail
            .as_ref()
            .map(|d| &d.session)
            .filter(|s| s.id == id)
            .or_else(|| self.sessions.iter().find(|s| s.id == id))
    }

    /// The project the new session screen starts in: the picked one, else the most recent.
    pub fn new_session_project(&self) -> Option<&BuildRepo> {
        match &self.selection {
            BuildSelection::New { project_id: Some(id) } => self.repos.iter().find(|r| &r.id == id),
            _ => None,
        }
        .or_else(|| super::space_build::recent_projects(&self.repos).first().and_then(|r| self.repos.iter().find(|x| x.id == r.id)))
    }

    /// The project of the open session, for the tree's expanded folder.
    pub fn open_project_id(&self) -> Option<String> {
        match &self.selection {
            BuildSelection::Session(_) => self.open_session().and_then(|s| s.repo_id.clone()),
            BuildSelection::New { .. } => self.new_session_project().map(|r| r.id.clone()),
        }
    }

    /// Applies a fresh session list: without a choice, the newest session opens.
    pub fn set_sessions(&mut self, sessions: Vec<BuildSession>) {
        self.sessions = sessions;
        if !self.chose_new
            && matches!(self.selection, BuildSelection::New { .. })
            && let Some(first) = super::space_build::latest_sessions(&self.sessions).first()
        {
            self.selection = BuildSelection::Session(first.id.clone());
        }
    }

    /// Opens a session, clearing what belonged to the one before.
    pub fn select_session(&mut self, id: &str) {
        if self.open_session_id() == Some(id) {
            return;
        }
        self.selection = BuildSelection::Session(id.to_owned());
        self.chose_new = false;
        self.clear_session_reads();
    }

    /// Shows the new session screen in `project_id` (or the current project).
    pub fn start_new(&mut self, project_id: Option<String>) {
        let project_id = project_id.or_else(|| self.open_project_id());
        self.selection = BuildSelection::New { project_id };
        self.chose_new = true;
        self.clear_session_reads();
    }

    fn clear_session_reads(&mut self) {
        self.detail = None;
        self.thread = ThreadMessages::default();
        self.git = Load::Idle;
        self.disk = None;
        self.overview = None;
        self.tree = Load::Idle;
        self.file = Load::Idle;
        self.diff = Load::Idle;
        self.processes = Load::Idle;
        self.log_lines.clear();
        self.log_next = None;
        self.action_error = None;
        self.review_pending = None;
        self.force_delete = None;
    }
}
