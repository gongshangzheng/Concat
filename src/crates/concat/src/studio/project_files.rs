// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors
//! Projects: opening, saving, recents and templates.

use super::*;

impl Studio {
    // ── projects ──

    /// Opens a project as the session and leaves the launch screen, or
    /// says why it could not.
    pub fn open_project(&mut self, info: ProjectInfo) -> Result<(), String> {
        let name = info.name.clone();
        let began = std::time::Instant::now();
        let opened = self.open_project_timed(info);
        match &opened {
            Ok(()) => {
                if self.session.is_some() {
                    let doc = self.committed();
                    let tracks = match doc_view::lanes(doc).len() {
                        1 => "1 track".to_owned(),
                        count => format!("{count} tracks"),
                    };
                    log::info!(
                        "project: opened {name} in {} · {tracks}, {}, {}",
                        concat_log::span(began.elapsed()),
                        clips_of(doc_view::items(doc).len()),
                        concat_log::span(std::time::Duration::from_secs_f64(
                            doc_view::secs(doc_view::duration(doc)).max(0.0)
                        )),
                    );
                }
            }
            Err(error) => {
                let left = if self.session.is_some() {
                    format!("{} stays open", self.project_name)
                } else {
                    "the launch screen stays up".to_owned()
                };
                log::error!("project: opening {name} failed: {error}; {left}");
            }
        }
        // A Text to speech pane the layout brought back, or one the last
        // project left up, opens on this project's selection and bin.
        if opened.is_ok() && self.dock.contains(crate::ui::PaneKind::Speech) && !self.speech.running
        {
            self.handle(crate::panes::Msg::Speech(
                crate::panes::speech::SpeechMsg::Open,
            ));
        }
        // The review notes are this project's file, and a panel left up
        // across a close and an open reads it again: what it shows is the
        // sidecar as it is now, not the copy the last project left in
        // memory.
        if opened.is_ok() && self.review.is_open() {
            self.handle(crate::panes::Msg::Review(
                crate::panes::review::ReviewMsg::Reload,
            ));
        }
        opened
    }

    /// The project in the folder at `path`, read and opened: what Open and
    /// Recents do. A folder that will not read says so in the log as
    /// [`Studio::open_project`] does for one that will not open.
    pub fn open_project_at(&mut self, path: &str) -> Result<(), String> {
        let info = projects::open(path).inspect_err(|error| {
            let left = if self.session.is_some() {
                format!("{} stays open", self.project_name)
            } else {
                "the launch screen stays up".to_owned()
            };
            log::error!(
                "project: reading {} failed: {error}; {left}",
                file_name_of(path)
            );
        })?;
        self.open_project(info)
    }

    /// Starts a new project from a saved template, asking for one file for
    /// each placeholder slot before unpacking it.
    pub fn use_template(&mut self, path: &str) {
        let Some(info) = self
            .saved_templates
            .iter()
            .find(|template| template.path == path)
            .cloned()
        else {
            self.notify(&t("studio.templateNoLongerAvailable"), true);
            return;
        };
        let location = self.start.location.clone();
        if location.trim().is_empty() {
            self.notify(&t("start.chooseWhereProjectFolder"), true);
            return;
        }
        let name = next_template_project_name(&info.name, &location);
        choose_template_slots(info, location, name, 0, Vec::new());
    }

    /// [`Studio::open_project`], which says how it went.
    fn open_project_timed(&mut self, info: ProjectInfo) -> Result<(), String> {
        log::debug!("project: opening {}", info.path);
        // File › Open and Recents from a window with a project in it: that
        // project is closed first, as a close would - saved, its folder let
        // go, its jobs stopped. Swapping the session alone dropped what the
        // last autosave had not written yet and kept the old folder locked
        // against every other Concat for the rest of the run. A save that
        // fails keeps it open and the other one shut.
        if let Some(open) = self
            .session
            .as_ref()
            .map(|session| session.path().to_owned())
        {
            if same_folder(&open, &info.path) {
                log::debug!("project: {} is already open", info.name);
                return Ok(());
            }
            self.save_and_release()
                .map_err(|error| tf("studio.couldNotSave", &[&error]))?;
        }
        match self
            .host
            .open_projects
            .claim(&info.path, concat_api::Holder::Window)
        {
            Ok(()) => {}
            Err(concat_api::Refusal::Here(_)) => {
                return Err(t("studio.projectOpenThroughRemote"));
            }
            // Another process has it - a second window, an agent's
            // `concat --mcp`, the CLI - and two saving one folder lose
            // each other's work.
            Err(concat_api::Refusal::Elsewhere(owner)) => {
                let pid = owner
                    .pid
                    .map(|pid| pid.to_string())
                    .unwrap_or_else(|| "?".to_owned());
                log::debug!("project: {} is held by process {pid}", info.path);
                return Err(tf("studio.projectOpenElsewhere", &[&pid]));
            }
        }
        // When the project was last saved, read before anything opening it
        // can write: what tells a voiceover it lost from one taken out of
        // it; see `voiceover::lost_takes`.
        let saved = std::fs::metadata(projects::manifest_path(std::path::Path::new(&info.path)))
            .and_then(|meta| meta.modified())
            .ok();
        match Session::open_info(&info) {
            Ok(session) => {
                if let Err(error) = projects::remember(&self.host.dirs.config, &info) {
                    log::warn!(
                        "project: adding {} to Recents failed: {error}; it opens all the same",
                        info.name
                    );
                }
                self.pause();
                // The proxies of media no longer in the project, or read
                // as a range they no longer are, go now: nothing else
                // sweeps cache/proxy.
                let project_dir = std::path::Path::new(session.path());
                let document = session.document();
                let kept: HashSet<std::path::PathBuf> = doc_view::bin(&document)
                    .filter_map(|(_, item)| {
                        concat_host::proxy::path_for(
                            project_dir,
                            &item.path,
                            item.range.as_ref().and_then(concat_export::engine_range),
                            matches!(item.color, model::ColorSpace::Hlg | model::ColorSpace::Pq),
                        )
                    })
                    .collect();
                let swept = concat_host::proxy::sweep(project_dir, &kept);
                if swept > 0 {
                    log::debug!(
                        "project: {swept} stale proxies swept from {}",
                        project_dir.display()
                    );
                }
                self.session = Some(session);
                self.refresh_document();
                // The relink dialog belongs to the project that opened it;
                // this project's own check follows below.
                self.relink = Default::default();
                self.unread_pending = None;
                crate::host::next_project_epoch();
                self.forget_art();
                self.art_failed.clear();
                self.art_stamp = None;
                self.proxied.clear();
                self.echo = None;
                self.dirty = false;
                self.project_name = info.name.clone();
                self.export.name = projects::folder_name(&info.name);
                // Destination: a Browse pick remembered for this project, or
                // the project folder - also when the pick has since gone (a
                // drive unplugged, a folder deleted), so an export is never
                // sent somewhere it cannot be written. Resolution is set when
                // the sheet opens.
                self.export.folder = self
                    .prefs
                    .export_folders
                    .get(&info.path)
                    .filter(|folder| std::path::Path::new(folder.as_str()).is_dir())
                    .cloned()
                    .unwrap_or_else(|| info.path.clone());
                self.selection.clear();
                self.transition_selected = None;
                self.media.selected.clear();
                self.playhead = 0.0;
                self.handle(crate::panes::Msg::Timeline(
                    crate::panes::timeline::TimelineMsg::Reset,
                ));
                self.on_start = false;
                self.handle(crate::panes::Msg::Monitor(
                    crate::panes::monitor::MonitorMsg::Opened,
                ));
                self.recents = projects::recents(&self.host.dirs.config);
                self.host.monitor.clear();
                self.audition = None;
                self.revision += 1;
                self.flat = None;
                self.sync_audio();
                self.request_media_art();
                self.request_preview();
                self.ensure_cutouts();
                self.ensure_stabilizers();
                self.ensure_voices();
                self.ensure_regions();

                // Effects this build no longer has, named once as the project
                // opens: their links stay in the clips, marked not installed.
                let retired = retired_effects(self.committed());
                if !retired.is_empty() {
                    self.notify(&tf("studio.retiredEffects", &[&retired.join(", ")]), false);
                }
                // Effects that open as the ones standing in for them: the
                // document changes when it is next saved, so say so.
                let upgraded = self
                    .session
                    .as_ref()
                    .map(|session| upgraded_effects(session.upgraded()))
                    .unwrap_or_default();
                if !upgraded.is_empty() {
                    self.notify(
                        &tf("studio.upgradedEffects", &[&upgraded.join(", ")]),
                        false,
                    );
                }
                // Parts of the file this build cannot read - from a newer
                // Concat, or damaged - are kept in it unchanged, and the
                // person told once, after the other notices of this open.
                // A project of an earlier Concat, just made into one of
                // this one, is said instead: its document is new, so it
                // has nothing unread.
                let unread = self.session.as_ref().and_then(|session| {
                    session
                        .imported()
                        .map(earlier_notice)
                        .or_else(|| unread_notice(session.notes()))
                });

                // Log missing media to file for debugging
                if self.session.is_some() {
                    let missing = crate::panes::relink::missing_media(self.committed());
                    if !missing.is_empty() {
                        let log_path = std::path::Path::new(&info.path)
                            .join("cache")
                            .join("missing_media.log");
                        if let Ok(mut file) = std::fs::File::create(&log_path) {
                            use std::io::Write;
                            let _ = writeln!(file, "{} media files missing:", missing.len());
                            for m in &missing {
                                let _ = writeln!(file, "  - {} ({})", m.name, m.path);
                            }
                        }

                        self.handle(crate::panes::Msg::Relink(
                            crate::panes::relink::RelinkMsg::Show(missing),
                        ));
                    }
                }
                // The relink dialog opening now would hide the notice while
                // the person deals with it: it waits for the dialog to close.
                if let Some(notice) = unread {
                    if self.relink.open {
                        self.unread_pending = Some(notice);
                    } else {
                        self.warn(&notice);
                    }
                }
                // Voiceovers still recording when Concat last let this
                // project go without them - a crash, a quit without saving
                // - go back in Media.
                crate::panes::voiceover::recover_lost_takes(self, saved);
                Ok(())
            }
            Err(error) => {
                self.host.open_projects.release(&info.path);
                Err(error)
            }
        }
    }

    /// Looks for media the open project can no longer find, and opens the
    /// relink dialog on whatever is missing that the user has not already
    /// dismissed.
    ///
    /// Runs when the window is brought back to the front - the moment a
    /// person returns from moving a file - since the check
    /// [`Studio::open_project`] makes cannot see a file that went away
    /// afterwards: the bin and the timeline keep the item, the preview
    /// only fails to read it, and nothing else would say why.
    ///
    /// Returns whether the dialog changed, so the caller publishes only
    /// when there is something new to show.
    pub fn check_missing_media(&mut self) -> bool {
        if self.on_start || self.session.is_none() {
            return false;
        }
        let missing = crate::panes::relink::missing_media(self.committed());
        let before: Vec<String> = self
            .relink
            .items
            .iter()
            .map(|item| item.id.clone())
            .collect();
        let was_open = self.relink.open;
        self.handle(crate::panes::Msg::Relink(
            crate::panes::relink::RelinkMsg::Recheck(missing),
        ));
        let after: Vec<String> = self
            .relink
            .items
            .iter()
            .map(|item| item.id.clone())
            .collect();
        self.relink.open != was_open || before != after
    }

    /// Clears all cached artwork and waveforms from the current project.
    pub fn clear_project_cache(&mut self) {
        let Some(path) = self
            .session
            .as_ref()
            .map(|session| session.path().to_string())
        else {
            return;
        };
        match concat_host::projects::clear_cache(&path) {
            Ok(count) => self.notify(&format!("Cleared {count} cache files"), false),
            Err(error) => self.notify(&format!("Cache clear failed: {error}"), true),
        }
        self.request_media_art();
        self.request_preview();
    }

    /// Saves, then closes the session and returns to the launch screen.
    ///
    /// The save is made here and now, on this thread, and nothing is let
    /// go unless it landed: a save that fails keeps the project open - its
    /// session, its edits, its history and its jobs - says why in a
    /// notice, and gives the reason back to the way out that asked, which
    /// may offer to quit without it.
    pub fn close_project(&mut self) -> Result<(), String> {
        self.save_and_release().inspect_err(|error| {
            self.notify(&tf("studio.couldNotSave", &[error]), true);
        })
    }

    /// [`Studio::close_project`] without the notice: the project saved, then
    /// let go, or left open when the save fails.
    fn save_and_release(&mut self) -> Result<(), String> {
        log::debug!("project: closing {}", self.project_name);
        // Words still being typed land in the save, not on the floor.
        self.flush_commit();
        // So does a voiceover still being recorded, or stopped a moment ago
        // and not landed yet: put in this project's bin and on its
        // timeline as Stop would, for the save below to keep. Left to
        // Stop's own way, it was dropped on its way back and its file sat
        // in the audio folder unseen.
        if self.voiceover.holds_take() {
            self.handle(crate::panes::Msg::Voiceover(
                crate::panes::voiceover::VoiceoverMsg::ProjectClosing,
            ));
        }
        self.pause();
        // Captured after every autosave still on its way, so one that
        // reaches the disk later is passed over rather than put back.
        if let Some(session) = self.session.as_mut() {
            let pending = session.prepare_save(None);
            if let Err(error) = concat_host::session::write_save(&pending) {
                log::error!(
                    "project: saving {} to close it failed: {error}; it stays open",
                    self.project_name
                );
                self.dirty = true;
                return Err(error);
            }
        }
        let name = self.session.is_some().then(|| self.project_name.clone());
        self.release_project();
        if let Some(name) = name {
            log::info!("project: closed {name}");
        }
        Ok(())
    }

    /// Asks whether to quit though the project could not be saved: the
    /// window's ways out call it when `close_project` refused.
    pub fn offer_quit_without_saving(&mut self, error: String) {
        self.confirm = Some(Confirm::QuitWithoutSaving { error });
    }

    /// Lets the open project go, unsaved: what `close_project` does once
    /// the save has landed, and what quitting without saving does instead.
    pub(super) fn release_project(&mut self) {
        self.host.cutouts.cancel();
        self.host.stabilizers.cancel();
        self.host.enhancers.cancel();
        self.host.reversers.cancel();
        self.enhance_jobs.clear();
        self.enhance_preview = None;
        self.enhance_previewing = None;
        self.enhance_ticked.clear();
        self.reverse_jobs.clear();
        self.let_merge_go();
        self.cutout_jobs.clear();
        self.stabilize_jobs.clear();
        self.stabilize_retry.clear();
        self.failed_analyses.clear();
        self.cancel_voices();
        self.region_job = None;
        self.picking = None;
        self.autosave.stop();
        // The launch screen's card for this project is read again: the
        // edit just made may have moved its first frame and its length.
        // The old poster stays up until the new one replaces it.
        if let Some(session) = self.session.as_ref() {
            self.cards.remove(session.path());
        }
        if let Some(session) = self.session.as_ref() {
            self.host.open_projects.release(session.path());
        }
        self.session = None;
        self.refresh_document();
        // Whatever a worker still brings back for this project is dropped
        // at delivery; the sheets that were waiting on one stop waiting.
        crate::host::next_project_epoch();
        self.forget_art();
        self.art_failed.clear();
        self.art_stamp = None;
        self.proxied.clear();
        self.captions.running = false;
        self.captions.pace = Default::default();
        self.speech.running = false;
        self.speech.pace = Default::default();
        // The read-aloud panel is of the project that is closing, and it
        // was left holding it. Two things go with the project here, in this
        // order.
        //
        // The run first, through the panel's own Cancel: the worker's stop
        // flag is the panel's private state, so a stop asked for any other
        // way could only be a drop, and a drop stops no thread. Left to run,
        // the answer is not lost to a check the panel makes - it never comes
        // back at all: `deliver` drops a result whose project epoch has gone
        // (`crate::host::next_project_epoch` above), and the `Finished` message that
        // would have taken `running` back out of the panel is dropped with
        // it. The panel kept the run for ever: the bar stood still, the
        // button was never ready again, and the next project's panel opened
        // on it (audit 2026-12-08, #6).
        //
        // Then the panel, which is what a finished run would have left on
        // it: the candidates, the transcript they were counted against, and
        // the ticks. `Cancel` forgets those too, but it returns at once when
        // there is no run - and a list from a run that already finished is
        // exactly the one that survives a project change. A cut made from
        // that list is counted against the closed project's sound while the
        // timeline under it is the next project's.
        //
        // The panel goes away with the project it was opened on; pressing its
        // button opens it again, on this project's clips. A panel left up
        // over the launch screen and the next project, holding the last one's
        // run, was the other half of the same defect.
        self.handle(crate::panes::Msg::Analysis(
            crate::panes::analysis::AnalysisMsg::Cancel,
        ));
        self.analysis = crate::panes::analysis::AnalysisPane::default();
        // The Dubbing panel is the window's, not the project's, but its run
        // is stopped when the project it was opened on goes; a late bridge
        // report is dropped by the job id in a fresh pane.
        self.handle(crate::panes::Msg::Dub(
            crate::panes::dub::DubMsg::Cancel,
        ));
        self.dub = crate::panes::dub::DubPane::default();
        // No dialog about files the project that just closed could not
        // find stays up over the launch screen.
        self.relink = Default::default();
        self.source = None;
        // A take running as the project closes without a save - Quit
        // without saving - stops, keeping its file for the next open to
        // put back; the next project's speakers are not left silent.
        self.voiceover = Default::default();
        self.host.playback.set_muted(false);
        self.echo = None;
        self.dirty = false;
        self.selection.clear();
        self.transition_selected = None;
        self.gesture = Gesture::None;
        self.handle(crate::panes::Msg::Monitor(
            crate::panes::monitor::MonitorMsg::Closed,
        ));
        self.host.monitor.clear();
        self.audition = None;
        self.revision += 1;
        self.flat = None;
        self.host
            .playback
            .set_clips(std::path::PathBuf::new(), Vec::new());
        self.on_start = true;
        self.recents = projects::recents(&self.host.dirs.config);
    }

    /// Posters, the running time and the size on disk, for the recents not
    /// yet looked at, read on a worker. A missing folder has none to give.
    pub(super) fn request_posters(&mut self) {
        let wanted: Vec<String> = self
            .recents
            .iter()
            .filter(|recent| recent.present)
            .map(|recent| recent.info.path.clone())
            .filter(|path| !self.cards.contains_key(path) && !self.posters_pending.contains(path))
            .collect();
        for path in wanted {
            self.posters_pending.insert(path.clone());
            spawn(
                move || {
                    let cached = media::poster_cache(&path);
                    // A project with no poster - nothing on it, or nothing
                    // but black - keeps the film mark; see `poster_frame`.
                    let made = media::poster_frame(&path).is_ok();
                    let facts = ProjectFacts {
                        seconds: media::timeline_seconds(&path),
                        bytes: media::folder_bytes(std::path::Path::new(&path)),
                    };
                    (path, made.then_some(cached), facts)
                },
                |studio, _, _, (path, cached, facts)| {
                    studio.posters_pending.remove(&path);
                    if let Some(poster) = cached.and_then(|cached| image_at(&cached)) {
                        studio.posters.insert(path.clone(), poster);
                    }
                    studio.cards.insert(path, facts);
                },
            );
        }
    }

    /// Routes one message to its pane and applies it. The pane is taken out
    /// of the studio for the duration, so its `update` can be handed the
    /// rest of the window without borrowing itself twice; a pane never
    /// reads its own slot on the studio.
    pub fn handle(&mut self, msg: crate::panes::Msg) {
        // The activity trail: what the person did, for the log. A burst
        // - a wheel's zooms - is one line and a count; see `Burst`.
        if let Some(activity) = crate::panes::activity(&msg) {
            self.note_activity(activity);
        }
        match msg {
            crate::panes::Msg::Export(msg) => {
                let mut pane = std::mem::take(&mut self.export);
                pane.update(msg, self);
                self.export = pane;
            }
            crate::panes::Msg::Settings(msg) => {
                let mut pane = std::mem::take(&mut self.settings);
                pane.update(msg, self);
                self.settings = pane;
            }
            crate::panes::Msg::Captions(msg) => {
                let mut pane = std::mem::take(&mut self.captions);
                pane.update(msg, self);
                self.captions = pane;
            }
            crate::panes::Msg::Speech(msg) => {
                let mut pane = std::mem::take(&mut self.speech);
                pane.update(msg, self);
                self.speech = pane;
                self.speech_to_dock();
            }
            crate::panes::Msg::Voiceover(msg) => {
                let mut pane = std::mem::take(&mut self.voiceover);
                pane.update(msg, self);
                self.voiceover = pane;
            }
            crate::panes::Msg::Analysis(msg) => {
                let mut pane = std::mem::take(&mut self.analysis);
                pane.update(msg, self);
                self.analysis = pane;
            }
            crate::panes::Msg::Dub(msg) => {
                let mut pane = std::mem::take(&mut self.dub);
                pane.update(msg, self);
                self.dub = pane;
            }
            crate::panes::Msg::Review(msg) => {
                let mut pane = std::mem::take(&mut self.review);
                pane.update(msg, self);
                self.review = pane;
            }
            crate::panes::Msg::Sounds(msg) => {
                let mut pane = std::mem::take(&mut self.sounds);
                pane.update(msg, self);
                self.sounds = pane;
            }
            crate::panes::Msg::Account(msg) => {
                let mut pane = std::mem::take(&mut self.account);
                pane.update(msg, self);
                self.account = pane;
            }
            crate::panes::Msg::Relink(msg) => {
                let mut pane = std::mem::take(&mut self.relink);
                pane.update(msg, self);
                self.relink = pane;
                // However the dialog closed - every file found, the last one
                // removed, dismissed - the notice it held back goes up now.
                if !self.relink.open
                    && let Some(notice) = self.unread_pending.take()
                {
                    self.warn(&notice);
                }
            }
            crate::panes::Msg::Project(msg) => {
                let mut pane = std::mem::take(&mut self.project_sheet);
                pane.update(msg, self);
                self.project_sheet = pane;
            }
            crate::panes::Msg::Start(msg) => {
                let mut pane = std::mem::take(&mut self.start);
                pane.update(msg, self);
                self.start = pane;
            }
            crate::panes::Msg::Media(msg) => {
                let mut pane = std::mem::take(&mut self.media);
                pane.update(msg, self);
                self.media = pane;
            }
            crate::panes::Msg::Monitor(msg) => {
                let mut pane = std::mem::take(&mut self.monitor);
                pane.update(msg, self);
                self.monitor = pane;
            }
            crate::panes::Msg::Timeline(msg) => {
                let mut pane = std::mem::take(&mut self.lanes);
                pane.update(msg, self);
                self.lanes = pane;
            }
        }
    }
}

fn next_template_project_name(template_name: &str, location: &str) -> String {
    let mut suffix = 1u32;
    loop {
        let name = if suffix == 1 {
            template_name.to_owned()
        } else {
            format!("{template_name} {suffix}")
        };
        if !std::path::Path::new(location)
            .join(projects::folder_name(&name))
            .exists()
        {
            return name;
        }
        suffix += 1;
    }
}

fn choose_template_slots(
    info: concat_host::templates::TemplateInfo,
    location: String,
    name: String,
    index: usize,
    fills: Vec<concat_host::templates::SlotFill>,
) {
    let Some(slot) = info.slots.get(index).cloned() else {
        let template_path = info.path;
        let saved_location = location.clone();
        spawn_long(
            move || templates::instantiate(&template_path, &location, &name, fills),
            move |studio, _, _, result| match result {
                Ok(project) => match studio.open_project(project) {
                    Ok(()) => {
                        studio.start.location = saved_location.clone();
                        studio.prefs.last_project_location = Some(saved_location);
                        studio.prefs.save(&studio.host.dirs);
                    }
                    Err(error) => studio.notify(&error, true),
                },
                Err(error) => studio.notify(&error, true),
            },
        );
        return;
    };

    let title = tf("studio.chooseTemplateSlot", &[&slot.name]);
    crate::host::pick_files_then(title, None, move |studio, _, _, paths| {
        // A dialog closed without a file ends the new project quietly.
        if paths.is_empty() {
            return;
        }
        if paths.len() > 1 {
            studio.notify(&t("studio.chooseOneTemplateFile"), true);
            return;
        }
        let file = paths[0].to_string_lossy().into_owned();
        spawn(
            move || {
                let summary = media::probe(&file)?;
                if summary.kind != slot.kind {
                    return Err(tf("studio.templateSlotWrongKind", &[&slot.name]));
                }
                let media_id = slot
                    .media_id
                    .parse::<MediaId>()
                    .map_err(|error| format!("invalid template slot id: {error}"))?;
                Ok(concat_host::templates::SlotFill {
                    media_id,
                    item: summary.to_new_media(),
                })
            },
            move |studio, _, _, result| match result {
                Ok(fill) => {
                    let mut fills = fills;
                    fills.push(fill);
                    choose_template_slots(info, location, name, index + 1, fills);
                }
                Err(error) => studio.notify(&error, true),
            },
        );
    });
}

/// What the person is told when part of the project opened cannot be shown,
/// or None when all of it can.
/// The open's notes are the document's own words - what it set aside or
/// put right, and where - said in full in the notice, each once.
pub(super) fn unread_notice(notes: &[concat_doc::file::Note]) -> Option<String> {
    let mut said: Vec<String> = Vec::new();
    for note in notes {
        let line = note.to_string();
        if !said.contains(&line) {
            said.push(line);
        }
    }
    (!said.is_empty()).then(|| tf("studio.unreadKept", &[&said.join("; ")]))
}

/// What the person is told when the project opened was made with an
/// earlier Concat: that it is one of this Concat's now, that its original
/// file is kept in the project folder, and how many parts came over only
/// approximately. The log lists each of those.
pub(super) fn earlier_notice(notes: &[concat_doc::file::Note]) -> String {
    match notes.len() {
        0 => t("studio.earlierProject"),
        1 => t("studio.earlierProjectOne"),
        n => tf("studio.earlierProjectMany", &[&n.to_string()]),
    }
}

/// The Details panel's short count of what the project holds and cannot
/// show, or empty when it shows everything.
pub(super) fn unread_count(notes: &[concat_doc::file::Note]) -> String {
    match notes.len() {
        0 => String::new(),
        1 => t("configPane.notShownPartOne"),
        n => tf("configPane.notShownPartsMany", &[&n.to_string()]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use concat_doc::commands::Command;
    use concat_doc::file::Note;
    use concat_doc::model::{Media, MediaKind, Size};
    use std::path::Path;
    use std::sync::Arc;

    /// A scratch folder that removes itself when the test ends, pass, fail or
    /// panic - the pattern the close-out gate's own tests use.
    struct Scratch(std::path::PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "concat-switch-{tag}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("a scratch folder");
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Playback's way back to a window there is none of here.
    struct Silence;

    impl concat_host::playback::PlaybackEvents for Silence {
        fn position(&self, _seconds: f64) {}
        fn error(&self, _message: String) {}
    }

    /// A `Studio` with a project open, and the folders it writes in under
    /// `root`: the fields `Host::start` fills, with the scratch folder in
    /// place of the machine's. None where playback cannot start - it needs no
    /// device to, so that is a broken build rather than a quiet machine.
    fn studio_with_project(root: &Path, name: &str) -> Option<Studio> {
        let dirs = concat_host::AppDirs::under(root);
        let playback = concat_host::playback::Playback::start(Arc::new(Silence)).ok()?;
        let host = Host {
            titles: Arc::new(concat_host::Titles::new(&dirs)),
            cutouts: Arc::new(concat_host::Cutouts::new(&dirs.data)),
            stabilizers: Arc::new(concat_host::Stabilizers::new()),
            brushes: Arc::new(concat_host::Brushes::new(&dirs.data)),
            enhancers: Arc::new(concat_host::Enhancers::new(&dirs.data)),
            reversers: Arc::new(concat_host::Reversers::new()),
            playback,
            monitor: concat_host::preview::Monitor::new(),
            exporter: concat_host::export::Exporter::new(),
            transcriber: Arc::new(concat_speech::Transcriber::new()),
            speech: Arc::new(concat_speech::Speech::new()),
            dub: concat_api::concat_dub::Dub::new(),
            dirs,
            server: None,
            open_projects: concat_api::OpenProjects::default(),
        };
        let mut studio = Studio::new(host);
        let info = projects::create(root.to_str()?, name, 1920, 1080, 30, 1, [0, 0, 0, 255])
            .expect("a new project");
        studio.open_project(info).expect("the project opens");
        // One clip with sound on the main lane: what the panel lists.
        let lane = doc_view::lanes(studio.doc())[0];
        let media = Media {
            path: "/media/take.mov".to_owned(),
            name: "take.mov".to_owned(),
            size: Size::new(1920, 1080),
            kind: MediaKind::Video,
            length: Some(doc_view::len(3.0)),
            has_sound: true,
            ..Media::default()
        };
        let media = studio
            .apply(Command::AddMedia { media })
            .and_then(|id| id.typed::<concat_doc::model::MediaId>())
            .expect("the file is in the bin");
        studio.apply(Command::AddClip {
            media,
            lane,
            start: doc_view::tick(0.0),
            ripple: false,
        });
        Some(studio)
    }

    /// A read-aloud run belongs to the project it was started in. Letting a
    /// project go left the run in the panel - and dropped the answer that
    /// would have taken it out again, since the epoch it was started in went
    /// with the project - so the panel showed a bar that never moved and a
    /// button that was never ready again, over the launch screen and over the
    /// next project (audit 2026-12-08, #6).
    ///
    /// The panel's run state and the stop flag its worker reads are private
    /// to it, so this goes through the window's own messages and a real
    /// `Studio` over a real project: a run is started, the project is let go
    /// as a close lets it go, and the panel must hold nothing of it.
    #[test]
    fn letting_a_project_go_takes_its_read_aloud_run_with_it() {
        let _language = crate::i18n::language_lock();
        let scratch = Scratch::new("analysis");
        let Some(mut studio) = studio_with_project(&scratch.0, "Leaving") else {
            eprintln!("playback could not start here; skipped");
            return;
        };
        let epoch = crate::host::project_epoch();
        studio.handle(crate::panes::Msg::Analysis(
            crate::panes::analysis::AnalysisMsg::Run,
        ));
        let started = studio.analysis.data(&studio);
        assert!(started.running, "the run is under way: {}", started.message);
        studio.release_project();
        assert_ne!(
            crate::host::project_epoch(),
            epoch,
            "the project's jobs were told to stop"
        );
        let after = studio.analysis.data(&studio);
        assert!(!after.running, "the run went with the project");
        assert!(after.stage.is_empty(), "and so did what it was doing");
        assert!(
            studio.analysis.rows().is_empty(),
            "and the list a run leaves"
        );
        assert_eq!(after.source, -1, "no clip of the closed project is held");
    }

    #[test]
    fn a_project_of_an_earlier_concat_says_how_many_parts_came_over_approximately() {
        let note = Note {
            place: "clip \"a.mov\"".to_owned(),
            what: "its speed curve is approximated".to_owned(),
        };
        let none = earlier_notice(&[]);
        let one = earlier_notice(std::slice::from_ref(&note));
        let three = earlier_notice(&[note.clone(), note.clone(), note]);
        assert!(!none.is_empty());
        assert!(none != one && one != three);
        assert!(three.contains('3'), "{three}");
    }

    #[test]
    fn a_project_that_opened_whole_says_nothing() {
        assert_eq!(unread_notice(&[]), None);
        assert_eq!(unread_count(&[]), "");
    }

    #[test]
    fn each_note_is_said_once() {
        let note = Note {
            place: "item c12".to_owned(),
            what: "an effect this build cannot read is kept".to_owned(),
        };
        let notice = unread_notice(&[note.clone(), note.clone()]).expect("a notice");
        assert_eq!(notice.matches("item c12").count(), 1);
        assert!(!unread_count(&[note]).is_empty());
    }
}
