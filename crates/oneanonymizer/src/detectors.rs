//! The processes a workflow step's detector runs, each reading one text at a time.
use crate::{
    Input, Settings,
    domain::StepId,
    plugins::{Launch, Session, Siblings, locked},
};
use anyhow::Result;
use std::{
    collections::{BTreeMap, VecDeque},
    num::NonZeroUsize,
    sync::Mutex,
};

/// How long a step's processes run.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lifetime {
    /// Until the step has read its texts, before the steps that need it start.
    Step,
    /// Until the run ends, so a later scan of the same run finds them ready.
    Run,
}

/// The processes of every step of one run.
pub(crate) struct Detectors<'a> {
    pub(crate) settings: &'a Settings,
    lifetime: Lifetime,
    idle: Mutex<BTreeMap<StepId, Processes>>,
}
impl<'a> Detectors<'a> {
    pub(crate) fn new(settings: &'a Settings, lifetime: Lifetime) -> Self {
        Self {
            settings,
            lifetime,
            idle: Mutex::default(),
        }
    }
    /// What `read` gives for each of `texts`, by its index, for `step`: read by up to
    /// `plugins.processes` processes that `start` starts. Which process reads which text
    /// decides nothing in the result. The first failure ends all of them and is returned.
    pub(crate) fn read<T: Send>(
        &self,
        step: &StepId,
        texts: &[Input],
        start: impl Fn(&Launch) -> Result<Session> + Sync,
        read: impl Fn(&mut Session, usize) -> Result<T> + Sync,
    ) -> Result<Vec<T>> {
        let idle = locked(&self.idle).remove(step);
        let mut processes = idle.unwrap_or_else(|| Processes::new(self.settings, texts.len()));
        let answers = processes.read(self.settings, texts, start, read)?;
        match self.lifetime {
            Lifetime::Step => processes.shutdown()?,
            Lifetime::Run => {
                locked(&self.idle).insert(step.clone(), processes);
            }
        }
        Ok(answers)
    }
    /// End every process still running, as the plugin protocol asks.
    pub(crate) fn shutdown(self) -> Result<()> {
        let idle = std::mem::take(&mut *locked(&self.idle));
        idle.into_values().try_for_each(Processes::shutdown)
    }
}

/// One step's processes: a place for each, filled when a text first needs it.
struct Processes {
    siblings: Siblings,
    sessions: Vec<Option<Session>>,
    /// The place of the process that last read each text, which may remember most of it.
    readers: BTreeMap<TextId, usize>,
}
/// A text's source, and its line where it is one line of a diff.
type TextId = (String, Option<usize>);
fn text_id(text: &Input) -> TextId {
    (text.source.as_str().into_owned(), text.line)
}

/// The texts of one scan that no process has taken yet, by index.
struct Unread {
    /// Those each place's process read last, and at the end those no process has read.
    queues: Vec<VecDeque<usize>>,
}
impl Unread {
    fn new(texts: &[Input], places: usize, readers: &BTreeMap<TextId, usize>) -> Self {
        let mut queues = vec![VecDeque::new(); places + 1];
        for (index, text) in texts.iter().enumerate() {
            let place = readers.get(&text_id(text)).copied().unwrap_or(places);
            queues[place].push_back(index);
        }
        Self { queues }
    }
    /// The next text for the process at `place`: one it read before, else one none has, else
    /// one of another process's, so that none waits while a text is unread.
    fn take(&mut self, place: usize) -> Option<usize> {
        let new = self.queues.len() - 1;
        let own = self.queues[place].pop_front();
        own.or_else(|| self.queues[new].pop_front())
            .or_else(|| self.queues.iter_mut().find_map(VecDeque::pop_back))
    }
}
impl Processes {
    /// No more places than texts, so each process is told a number that can really run.
    fn new(settings: &Settings, texts: usize) -> Self {
        let places = settings.processes().get().min(texts.max(1));
        Self {
            siblings: Siblings::default(),
            sessions: (0..places).map(|_| None).collect(),
            readers: BTreeMap::new(),
        }
    }
    fn read<T: Send>(
        &mut self,
        settings: &Settings,
        texts: &[Input],
        start: impl Fn(&Launch) -> Result<Session> + Sync,
        read: impl Fn(&mut Session, usize) -> Result<T> + Sync,
    ) -> Result<Vec<T>> {
        let siblings = &self.siblings;
        let launch = Launch {
            settings,
            siblings,
            processes: NonZeroUsize::new(self.sessions.len()).unwrap_or(NonZeroUsize::MIN),
        };
        // A detector is started even for no text, so a broken one is always reported.
        if let Some(first @ None) = self.sessions.first_mut() {
            *first = Some(start(&launch)?);
        }
        let unread = Unread::new(texts, self.sessions.len(), &self.readers);
        let unread = Mutex::new(unread);
        let answers = Mutex::new(BTreeMap::new());
        let failure = Mutex::new(None);
        let work = |place: usize, session: &mut Option<Session>| -> Result<()> {
            loop {
                let Some(index) = locked(&unread).take(place) else {
                    return Ok(());
                };
                let session = match session {
                    Some(session) => session,
                    None => session.insert(start(&launch)?),
                };
                let answer = read(session, index)?;
                locked(&answers).insert(index, (place, answer));
            }
        };
        std::thread::scope(|scope| {
            for (place, session) in self.sessions.iter_mut().enumerate() {
                let (work, failure) = (&work, &failure);
                scope.spawn(move || {
                    if let Err(error) = work(place, session) {
                        // What the others report once ended follows from this failure.
                        locked(failure).get_or_insert(error);
                        siblings.end();
                    }
                });
            }
        });
        if let Some(error) = locked(&failure).take() {
            return Err(error);
        }
        let answers = std::mem::take(&mut *locked(&answers));
        let read_by = answers.values().map(|(place, _)| *place);
        self.readers.extend(texts.iter().map(text_id).zip(read_by));
        Ok(answers.into_values().map(|(_, answer)| answer).collect())
    }
    fn shutdown(self) -> Result<()> {
        let mut sessions: Vec<Session> = self.sessions.into_iter().flatten().collect();
        // Asked together, so they end side by side.
        sessions.iter_mut().try_for_each(Session::ask_to_end)?;
        sessions.into_iter().try_for_each(Session::ended)
    }
}
