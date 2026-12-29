//! App-level assistant orchestration: sending requests, steering, polling and build loops.
use super::*;

impl App {
    pub fn send_agent(&mut self, text: &str, ctx: Context) -> Result<()> {
        let run = self.last_result();
        self.agent.steered_from = None;
        self.request("You", text, text, run, ctx)?;
        self.agent.auto.restart();
        Ok(())
    }

    /// Goes on after a build or simulation that the assistant asked for.
    pub(super) fn send_result(&mut self, report: Report, ctx: &Context) -> Result<()> {
        let (short, kind) = (report.short.clone(), report.kind);
        self.request(SIFLUX, &short, &runs::task(kind, &self.agent.auto), Some(report), ctx.clone())
    }

    /// Sends `task`, which the chat shows as `text` from `role`.
    fn request(&mut self, role: &str, text: &str, task: &str, run: Option<Report>, ctx: Context) -> Result<()> {
        if self.ai_disabled {
            return Err("AI features are disabled".into());
        }
        if !self.agent.ready() {
            return Err("Finish the current request first.".into());
        }
        if !self.agent.chat_only && !self.finish_fields() {
            return Err("Finish the circuit edit first.".into());
        }
        let (board, trusted) = (self.board(), self.trusts());
        let agent = &mut self.agent;
        let label = agent.provider.label();
        let key = agent.key().cloned();
        if agent.provider.needs_key() && key.is_none() {
            return Err(match agent.keys.state(agent.provider) {
                State::Waiting => format!("The password store has not opened your {label} key yet."),
                _ => format!("Add your {label} API key first."),
            }
            .into());
        }
        let model = agent.choices().into_iter().nth(agent.model).ok_or_else(|| {
            if agent.catalog.loading() {
                format!("Detecting {label} models. Try again in a moment.")
            } else {
                format!("No {label} model available. Install or load a model, then click No models below to check again.")
            }
        })?;
        let vision = agent.provider.supports_images() && model.vision;
        let current_images: Vec<images::Attachment> =
            if role == "You" { agent.images.pending.iter().map(|p| p.meta.clone()).collect() } else { Vec::new() };
        let choice = Choice { effort: agent.level(&model), name: model.id, key, session: agent.session.clone() };
        let folder = self.chats.folder().to_owned();
        let (prompt, covered_files, image_parts) = agent.prompt_with_images(
            &self.project,
            board,
            task,
            &current_images,
            vision,
            Some(&self.book),
            &folder,
            run.clone(),
            trusted,
        )?;
        let circuit = (!agent.chat_only && self.project.graph.is_some()).then(|| {
            let mut project = self.project.clone();
            for (name, text) in covered_files {
                project.files.insert(name, text);
            }
            Circuit {
                project,
                free: self.canvas.free,
                rounds: if agent.calculates() { calculate::ROUNDS } else { 0 },
                pins: run.as_ref().and_then(|run| run.states.clone()),
            }
        });
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        // Only steer a newly started job if another follow-up is added while it is in flight.
        let steer = Arc::new(AtomicBool::new(false));
        let steer_flag = steer.clone();
        let interrupt = Arc::new(AtomicBool::new(false));
        let message_index = (role == "You").then_some(agent.messages.len());
        let scope = if agent.chat_only {
            "Chat only".to_owned()
        } else {
            let count = self.project.shared_files().count();
            let files = if count == 1 { "1 file".to_owned() } else { format!("{count} files") };
            let wiring = if self.project.graph.is_some() { " · wiring" } else { "" };
            format!("{} · {files}{wiring}", board.id)
        };
        let activity = Arc::new(Mutex::new(Activity::new(scope)));
        let progress = activity.clone();
        let provider = agent.provider;
        #[cfg(test)]
        let scripted = agent.scripted.take();
        #[cfg(test)]
        let scripted_thinking = agent.scripted_thinking.take();
        #[cfg(test)]
        let scripted_wait = agent.scripted_wait.take();
        let handle = thread::Builder::new().name("siflux-agent".into()).spawn(move || {
            let report = |event: Progress<'_>| {
                if let Ok(mut activity) = progress.lock() {
                    activity.record(event);
                }
                ctx.request_repaint();
            };
            let send = |prompt: &str, calculate: bool, report: crate::assistant::provider::Report<'_>| {
                provider
                    .request(prompt, &image_parts, &choice, calculate, &flag, report)
                    .map_err(|e| e.to_string())
            };
            #[cfg(test)]
            let send = {
                let _ = send;
                let mut replies = scripted.iter().flat_map(|replies| replies.lines());
                let mut thinking = scripted_thinking;
                let wait = scripted_wait;
                let flag = flag.clone();
                move |_: &str, _: bool, report: crate::assistant::provider::Report<'_>| {
                    if let Some(thought) = thinking.take().filter(|t| !t.is_empty()) {
                        report(Progress::Stage("Thinking"));
                        report(Progress::Thinking(&thought));
                    }
                    if let Some(gate) = &wait {
                        while gate.load(Ordering::Relaxed) && !flag.load(Ordering::Relaxed) {
                            thread::sleep(std::time::Duration::from_millis(5));
                        }
                    }
                    if flag.load(Ordering::Relaxed) {
                        return Err("Stopped".to_string());
                    }
                    let reply =
                        replies.next().map(str::to_owned).ok_or_else(|| "No scripted response".to_string())?;
                    let mut stream = stream::ReplyStream::new();
                    stream.push(&reply, |t| report(Progress::Thinking(t)), |r| report(Progress::Reply(r)));
                    Ok(reply)
                }
            };
            let answer = calculate::converse(circuit, prompt, &flag, &steer_flag, &report, send);
            ctx.request_repaint();
            answer
        })?;
        agent.job = Some(Job {
            activity,
            base: (!agent.chat_only).then(|| (self.project.clone(), board, self.canvas.free)),
            message_index,
            stop,
            steer,
            interrupt,
            handle,
        });
        if agent.chat_only {
            agent.chat_questions.insert(agent.messages.len());
        }
        // Most projects hide the same every time, so only a change is worth a line.
        let hid = agent.hid.take();
        if agent.notes.values().next_back().unwrap_or(&None) != &hid {
            agent.notes.insert(agent.messages.len(), hid);
        }
        if !current_images.is_empty() {
            agent.attachments.insert(agent.messages.len(), current_images);
            agent.images.clear_pending();
        }
        agent.messages.push((role.into(), text.into()));
        agent.status.clear();
        agent.build = None;
        self.panes.close_changes();
        self.panes.reset_live_thinking();
        self.save_chat();
        Ok(())
    }

    /// End a live simulation with its result. Cancel anything else, or one that does not react.
    pub fn stop_run(&mut self) {
        if self.monitor.sample.ready && !self.monitor.contacts.stop && !self.assistant_waits() {
            self.monitor.contacts.stop = true;
        } else {
            self.cancel_run();
        }
    }

    /// Whether the run on is for an assistant, in the chat or outside.
    fn assistant_waits(&self) -> bool {
        self.agent.verifying() || self.bridge.runs(self.monitor.number())
    }

    pub fn cancel_run(&mut self) {
        // At once, since the app can be gone before the run has ended.
        self.bridge.wary |= self.bridge.runs.uploading() && self.bridge.runs(self.monitor.number());
        self.monitor.cancel();
        self.agent.steering_run = false;
        if self.agent.run.take().is_some() {
            self.agent.status = "Stopped".into();
            self.agent.pause_queue();
        }
    }

    fn poll_keys(&mut self, ctx: &Context) {
        let news = self.agent.keys.poll(&self.book, ctx);
        if news.changed {
            self.save_key_list();
        }
        if let Some(notice) = news.notice {
            self.notice = notice;
        }
    }
    /// The next start only asks the password store for keys on this list.
    pub fn save_key_list(&mut self) {
        if let Err(e) = self.save_preferences() {
            self.notice = format!("Preferences not saved. {e}");
        }
    }
    /// Whether the current in-flight LLM call, build/simulation, or upload read can be interrupted
    /// right now to steer immediately. Never aborts an active physical board flash.
    pub fn can_steer_now(&self) -> bool {
        !self.ai_disabled
            && self.dialog.is_none()
            && !self.agent.queued.is_empty()
            && (self.agent.busy() || self.agent.verifying() || self.agent.uploads.can_steer_now())
    }

    /// Interrupts the current in-flight step (LLM call, build/simulation, or upload check/read) and
    /// immediately dispatches the first pending follow-up as a steering message.
    pub fn steer_now(&mut self, ctx: &Context) {
        if !self.can_steer_now() {
            return;
        }
        self.agent.queued_paused = false;
        if self.agent.busy() {
            self.agent.interrupt_for_steer();
            ctx.request_repaint();
        } else if self.agent.verifying() {
            // Wait for the cancelled build/simulation worker to exit in `hand_back` before
            // starting the steered request so `self.monitor.busy()` is false when it runs.
            self.monitor.cancel();
            self.agent.steering_run = true;
            ctx.request_repaint();
        } else if self.agent.uploads.can_steer_now() {
            self.steer_upload_now(ctx);
        }
    }

    /// Sends the first pending follow-up prompt when the assistant is idle.
    pub fn dispatch_queued(&mut self, ctx: &Context) {
        let include = self.agent.steered_from.is_some();
        self.dispatch_steered(None, include, ctx);
    }

    /// Dispatches the first pending follow-up, optionally attaching a just-finished `run` report
    /// and/or preserving the active steered user prompt chain as context.
    pub(crate) fn dispatch_steered(&mut self, run: Option<Report>, include_unanswered: bool, ctx: &Context) {
        if self.ai_disabled || !self.agent.ready() || self.agent.queued.is_empty() {
            return;
        }
        let next = self.agent.queued.remove(0);
        self.agent.queued_paused = false;
        self.agent.build = None;
        let task = if include_unanswered { self.agent.steer_task(&next) } else { next.clone() };
        let report = run.or_else(|| self.last_result());
        if let Err(e) = self.request("You", &next, &task, report, ctx.clone()) {
            self.agent.queued.insert(0, next);
            self.agent.queued_paused = true;
            self.agent.steered_from = None;
            self.agent.status = e.to_string();
        } else {
            self.agent.auto.restart();
        }
    }

    pub fn poll_agent(&mut self, ctx: &Context) {
        self.poll_keys(ctx);
        if let Some(err) = self.agent.images.poll(ctx) {
            self.agent.status = err;
        }
        if !self.ai_disabled {
            self.agent.poll_models(ctx);
        }
        self.poll_uploads(ctx);
        if self.agent.verifying() && !self.monitor.busy() {
            self.hand_back(ctx)
        }
        if let Some(job) = &self.agent.job {
            // A part that the user moves would jump back.
            if !job.handle.is_finished() || self.canvas.holds(ctx) {
                ctx.request_repaint_after(std::time::Duration::from_millis(150));
                return;
            }
            let Some(job) = self.agent.job.take() else {
                return;
            };
            self.panes.reset_live_thinking();
            let thought = job.activity.lock().ok().and_then(|activity| {
                let text = activity.thinking.trim();
                (!text.is_empty()).then(|| Thought {
                    text: text.to_owned(),
                    seconds: activity.thinking_elapsed().map(|d| d.as_secs()),
                })
            });
            let answer = job.handle.join();
            if self.ai_disabled {
                return;
            }
            if job.interrupt.load(Ordering::Relaxed) {
                if self.agent.has_pending_steer() {
                    self.agent.steered_from = self.agent.steered_from.or(job.message_index);
                    if self.dialog.is_none() {
                        self.dispatch_steered(None, true, ctx);
                    }
                } else {
                    self.agent.steered_from = None;
                    if !self.agent.messages.is_empty() {
                        self.agent.status = "Stopped".into();
                    }
                }
                return;
            }
            if job.stop.load(Ordering::Relaxed) {
                self.agent.steered_from = None;
                if !self.agent.messages.is_empty() {
                    self.agent.status = "Stopped".into()
                }
                self.agent.pause_queue();
                return;
            }
            let before = self.agent.messages.len();
            let mut steered = false;
            let result = (|| -> Result<()> {
                let turn = answer.map_err(|_| "Assistant worker failed")??;
                let reply = match turn {
                    calculate::Turn::Steered => {
                        steered = true;
                        return Ok(());
                    }
                    calculate::Turn::Reply(reply) => reply,
                };
                if job.base.is_none() != self.agent.chat_only
                    || job.base.is_some_and(|(project, board, free)| {
                        !self.finish_fields()
                            || project != self.project
                            || board != self.board()
                            || free != self.canvas.free
                    })
                {
                    return Err("Project or board changed. Reply discarded. Send again.".into());
                }
                self.receive_agent(&reply)
            })();
            if steered {
                if self.agent.has_pending_steer() {
                    self.agent.steered_from = self.agent.steered_from.or(job.message_index);
                    if self.dialog.is_none() {
                        self.dispatch_steered(None, true, ctx);
                    }
                } else {
                    self.agent.steered_from = None;
                    if !self.agent.messages.is_empty() {
                        self.agent.status = "Stopped".into();
                    }
                }
                return;
            }
            if let Err(e) = result {
                self.agent.steered_from = None;
                self.agent.status = e.to_string();
                self.agent.pause_queue();
            }
            if self.agent.messages.len() > before {
                if self.agent.keep_thinking
                    && let Some(thought) = thought
                    && let Some(last) = self.agent.messages.len().checked_sub(1)
                {
                    self.agent.thoughts.insert(last, thought);
                }
                self.agent.steered_from = None;
                self.save_chat();
                if self.agent.has_pending_steer() && !self.ai_disabled {
                    // Steer immediately before auto-starting a build, simulation, or upload.
                    self.agent.build = None;
                } else {
                    self.go_on(ctx);
                }
            }
        }
        if self.agent.ready()
            && self.agent.build.is_none()
            && self.agent.has_pending_steer()
            && self.dialog.is_none()
            && !self.ai_disabled
        {
            self.dispatch_queued(ctx);
        }
    }

    pub fn receive_agent(&mut self, reply: &str) -> Result<()> {
        if self.ai_disabled {
            return Err("AI features are disabled".into());
        }
        // Check raw JSON syntax first so putting hidden values back cannot merge duplicate keys.
        embedded_lab::desktop::check_reply_syntax(reply).map_err(|error| {
            format!("{} returned an invalid change. Nothing applied. {error}", self.agent.provider.label())
        })?;
        let restored = self.agent.hidden.restore(reply, &self.project.files)?;
        let response =
            self.project.response(&restored, self.canvas.free, !self.agent.chat_only).map_err(|error| {
                format!("{} returned an invalid change. Nothing applied. {error}", self.agent.provider.label())
            })?;
        if self.agent.chat_only && response.edit.is_some() {
            return Err("Edits disabled in Chat only.".into());
        }
        self.agent.messages.push((self.agent.provider.label().into(), response.summary));
        if !response.commands.is_empty() {
            self.agent.commands.insert(self.agent.messages.len() - 1, response.commands);
        }
        if let Some((next, edit)) = response.edit {
            if self.dialog.is_some() || self.monitor.busy() {
                return Err("Editor busy. Changes discarded. Send again.".into());
            }
            let wired = next.graph != self.project.graph;
            self.accept(next, &edit)?;
            self.agent.mark_edited(edit);
            self.agent.status = if !wired && self.project.graph.is_some() {
                "Sketch applied · wiring unchanged · unsaved"
            } else {
                "Applied to editor · unsaved"
            }
            .into();
        }
        self.offer_build(&response.action);
        Ok(())
    }

    fn offer_build(&mut self, action: &str) {
        self.agent.counted = false;
        if let Some(last) = self.agent.messages.len().checked_sub(1)
            && (action != "none" && action != "upload" || self.agent.edits.contains_key(&last))
        {
            self.agent.builds.insert(last, Build::Waiting);
            self.agent.unbuilt = Some((last, self.project.clone(), self.board()));
        }
        if action != "none" {
            if let Err(e) = embedded_lab::desktop::check_build(self.board().id) {
                self.agent.status = e.to_string();
                self.agent.pause_queue();
                return;
            }
            if action == "upload" {
                match uploads::possible(&self.project, self.board()) {
                    Ok(()) => self.agent.build = Some((self.project.clone(), self.board(), runs::Action::Upload)),
                    Err(e) => {
                        self.agent.status = e.to_string();
                        self.agent.pause_queue();
                    }
                }
                return;
            }
            // Without a simulator, a build is what remains of a check.
            let simulate = action == "check" && embedded_lab::desktop::check_simulate(self.board().id).is_ok();
            if simulate && self.project.standalone_only() {
                self.agent.status = crate::project::ESP_ADC_SIMULATION_LIMIT.into();
                self.agent.pause_queue();
                return;
            }
            let wish = if simulate { runs::Action::Simulate } else { runs::Action::Build };
            self.agent.build = Some((self.project.clone(), self.board(), wish));
        }
    }

    /// Keeps the result with the reply when exactly the project it left behind was built,
    /// no matter where the user started that build.
    pub fn note_build(&mut self, running: bool) {
        let Some((index, project, board)) = &self.agent.unbuilt else { return };
        if !running && !self.monitor.busy() {
            return;
        }
        let Some(build) = self.monitor.build_outcome() else { return };
        let known = self.agent.builds.get(index) == Some(&build);
        if known || !self.monitor.source.as_ref().is_some_and(|(p, b)| b == board && p == project) {
            return;
        }
        self.agent.builds.insert(*index, build);
        self.save_chat();
    }
}
