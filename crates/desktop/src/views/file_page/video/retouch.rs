//! Retouching the clip under the playhead. A slider shows its effect on the frame on screen
//! while it moves; letting go changes the project, and the preview is rendered again behind it.
use std::{path::PathBuf, sync::Arc};

use gpui::{AppContext as _, Context, Entity, RenderImage, Subscription, Window};
use gpui_component::slider::{SliderEvent, SliderState};
use rushdino_video::{Clip, Edit, Project, Retouch, RetouchTool};

use super::super::playback;
use super::FilePage;
use crate::models::video_media::{preview_size, retouch::Still};

/// Which tools the panel shows.
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Group {
    #[default]
    Skin,
    Features,
    Face,
}

impl Group {
    pub(super) fn tools(self) -> &'static [RetouchTool] {
        match self {
            Self::Skin => &RetouchTool::SKIN,
            Self::Features => &RetouchTool::FEATURES,
            Self::Face => &RetouchTool::FACE,
        }
    }
}

#[derive(Default)]
pub(super) struct Panel {
    pub(super) group: Group,
    sliders: Vec<(RetouchTool, Entity<SliderState>)>,
    _moves: Vec<Subscription>,
    /// What a slider that is still held asks for, and for which clip.
    draft: Option<(String, Retouch)>,
    live: Option<Live>,
    /// Clips the last preview should have retouched and found no face in.
    pub(super) faceless: Vec<String>,
}

/// The frame on screen, retouched anew for every move of a slider.
struct Live {
    id: Arc<()>,
    clip: String,
    /// Where the playhead is.
    at: u64,
    /// The preview's own picture, and the retouch it has.
    base: Arc<RenderImage>,
    before: Retouch,
    frame: Frame,
    wanted: Retouch,
    shown: Option<Retouch>,
    /// One picture is made at a time, always for the newest setting.
    busy: bool,
}

/// The same frame as filmed.
#[derive(Clone)]
enum Frame {
    At {
        project: Arc<Project>,
        index: usize,
        frame: u64,
        source: PathBuf,
    },
    Read(Arc<Still>),
}

impl Frame {
    fn read(self) -> Result<Arc<Still>, String> {
        match self {
            Self::At {
                project,
                index,
                frame,
                source,
            } => Still::open(&project, index, frame, &source).map(Arc::new),
            Self::Read(still) => Ok(still),
        }
    }
}

impl Panel {
    pub(super) fn new(cx: &mut Context<FilePage>) -> Self {
        let sliders: Vec<_> = RetouchTool::all()
            .map(|tool| {
                let range = tool.range();
                let slider = cx.new(|_| {
                    SliderState::new()
                        .min(*range.start() as f32)
                        .max(*range.end() as f32)
                        .step(1.0)
                        .default_value(0.0)
                });
                (tool, slider)
            })
            .collect();
        let moves = sliders
            .iter()
            .map(|(tool, slider)| {
                let tool = *tool;
                cx.subscribe(slider, move |this, _, event, cx| match event {
                    SliderEvent::Change(value) => {
                        this.drag_retouch(tool, f64::from(value.end()), cx);
                    }
                    SliderEvent::Release(_) => this.drop_retouch(cx),
                })
            })
            .collect();
        Self {
            sliders,
            _moves: moves,
            ..Self::default()
        }
    }

    pub(super) fn slider(&self, tool: RetouchTool) -> Option<&Entity<SliderState>> {
        self.sliders
            .iter()
            .find_map(|(of, slider)| (*of == tool).then_some(slider))
    }

    /// The retouch the panel shows for a clip: the project's, or what a held slider asks for.
    pub(super) fn of(&self, clip: &Clip) -> Retouch {
        self.draft
            .as_ref()
            .filter(|(id, _)| *id == clip.id)
            .map_or(clip.retouch, |(_, draft)| *draft)
    }

    /// Puts the sliders where a clip has them, after another clip, an undo or a bot's edit.
    pub(super) fn sync(&self, clip: &Clip, window: &mut Window, cx: &mut Context<FilePage>) {
        let retouch = self.of(clip);
        for (tool, slider) in &self.sliders {
            let amount = retouch.get(*tool) as f32;
            if slider.read(cx).value().end() != amount {
                slider.update(cx, |slider, cx| slider.set_value(amount, window, cx));
            }
        }
    }

    /// The picture on screen is no longer the one the sliders worked on.
    pub(super) fn settle(&mut self) {
        self.live = None;
    }
}

impl FilePage {
    fn drag_retouch(&mut self, tool: RetouchTool, amount: f64, cx: &mut Context<Self>) {
        let v = &mut self.video;
        let Some(index) = v.selected() else { return };
        v.pause_playback();
        let Some(clip) = v.project.as_ref().map(|project| &project.clips[index]) else {
            return;
        };
        let draft = v.retouch.of(clip).with(tool, amount);
        v.retouch.draft = Some((clip.id.clone(), draft));
        self.show_retouch(cx);
        cx.notify();
    }

    fn drop_retouch(&mut self, cx: &mut Context<Self>) {
        let v = &mut self.video;
        let Some((id, retouch)) = v.retouch.draft.take() else {
            return;
        };
        let index = v
            .project
            .as_ref()
            .and_then(|project| project.clips.iter().position(|clip| clip.id == id));
        if let Some(index) = index {
            self.edit_retouch(Edit::SetRetouch { index, retouch }, cx);
        }
    }

    /// Sets the whole retouch of a clip at once.
    pub(super) fn set_retouch(&mut self, index: usize, retouch: Retouch, cx: &mut Context<Self>) {
        let v = &mut self.video;
        let Some(clip) = v.project.as_ref().and_then(|p| p.clips.get(index)) else {
            return;
        };
        v.retouch.draft = Some((clip.id.clone(), retouch));
        v.pause_playback();
        self.show_retouch(cx);
        self.drop_retouch(cx);
    }

    /// Changes the project and keeps the picture on screen until the new preview is ready.
    pub(super) fn edit_retouch(&mut self, edit: Edit, cx: &mut Context<Self>) {
        let v = &mut self.video;
        let live = v.retouch.live.take();
        let picture = v.player.take_picture();
        self.edit_video(edit, cx);
        self.video.retouch.live = live;
        self.video.player.hold(picture);
        self.make_retouched(cx);
    }

    /// Shows the held slider's setting on the frame on screen. Without a preview there is no
    /// frame to show it on, and the setting waits for the next one.
    pub(super) fn show_retouch(&mut self, cx: &mut Context<Self>) {
        let v = &mut self.video;
        let (Some(index), Some(project)) = (v.selected(), v.project.as_ref()) else {
            return;
        };
        let clip = &project.clips[index];
        let Some((_, wanted)) = v.retouch.draft.as_ref().filter(|(id, _)| *id == clip.id) else {
            return;
        };
        let wanted = *wanted;
        if let Some(live) = v
            .retouch
            .live
            .as_mut()
            .filter(|live| live.clip == clip.id && live.at == v.position)
        {
            live.wanted = wanted;
        } else {
            let (Some(base), Some(source)) = (
                v.player.settled().filter(|_| v.proxy.is_some()),
                v.media.file(&clip.path),
            ) else {
                return;
            };
            let start = project.clip_start(index).unwrap_or_default();
            v.retouch.live = Some(Live {
                id: Arc::new(()),
                clip: clip.id.clone(),
                at: v.position,
                base,
                before: clip.retouch,
                frame: Frame::At {
                    index,
                    frame: v.position - start,
                    source,
                    project: Arc::new(project.clone()),
                },
                wanted,
                shown: None,
                busy: false,
            });
        }
        self.make_retouched(cx);
    }

    fn make_retouched(&mut self, cx: &mut Context<Self>) {
        let v = &mut self.video;
        let (Some(live), Some(project)) = (&mut v.retouch.live, &v.project) else {
            return;
        };
        if live.busy || (live.shown == Some(live.wanted) && v.player.holds()) {
            return;
        }
        live.busy = true;
        let size = preview_size(&project.aspect);
        let id = live.id.clone();
        let (frame, base) = (live.frame.clone(), live.base.clone());
        let (before, wanted) = (live.before, live.wanted);
        cx.spawn(async move |this, cx| {
            let made = cx
                .background_executor()
                .spawn(async move {
                    let still = frame.read()?;
                    let base = base.as_bytes(0).ok_or("The frame is gone")?;
                    let picture = playback::shown(size, still.redo(base, &before, &wanted));
                    Ok::<_, String>((still, picture))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let v = &mut this.video;
                let Some(live) = v
                    .retouch
                    .live
                    .as_mut()
                    .filter(|live| Arc::ptr_eq(&live.id, &id))
                else {
                    return;
                };
                // After a failure it stays busy and shows nothing: the preview that follows
                // says what is wrong with the clip.
                if let Ok((still, picture)) = made {
                    live.busy = false;
                    live.frame = Frame::Read(still);
                    live.shown = Some(wanted);
                    v.player.hold(picture);
                    v.player.free(cx);
                    this.make_retouched(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }
}
