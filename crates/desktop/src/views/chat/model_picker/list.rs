//! What the model picker lists, and in what order: the models that bots already use, then every
//! provider's own, the longest catalogs folded. A search goes over all of them at once, by words.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use gpui::SharedString;

use crate::models::{AgentSummary, AvailableModel, ProviderProfileSummary};

/// A provider with more models than this lists a few of them, and the rest when asked.
const FOLD_OVER: usize = 8;
/// How many of them that is, and the most that the models in use take up.
const A_FEW: usize = 5;
/// A list that shows this many rows at once needs no shortcut to the models in use.
const SHORT_LIST: usize = 9;
/// The longest a model's description gets where the pointer rests on it.
const ABOUT_LETTERS: usize = 140;

/// A provider and one of its models, by their ids.
pub(super) type Choice = (String, String);

pub(super) struct Model {
    pub provider: usize,
    pub id: String,
    pub label: SharedString,
    pub about: Option<SharedString>,
    pub is_free: bool,
    released_at: Option<i64>,
    name: Words,
    /// What it also answers to: its id, its provider, that it is free.
    also: Words,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Loaded {
    Yes,
    NotYet,
    Failed,
}

pub(super) struct Provider {
    pub id: String,
    pub name: SharedString,
    pub kind: String,
    pub loaded: Loaded,
    default_model: String,
    models: Range<usize>,
}

/// Every provider's models, read once for as long as the server's answer stays the same.
#[derive(Default)]
pub(super) struct Catalog {
    pub providers: Vec<Provider>,
    pub models: Vec<Model>,
}

/// Where a model's row stands. One that bots use has a row there and one at its provider's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    InUse,
    Provider,
    Found,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Row {
    InUse,
    Provider(usize),
    Model { model: usize, place: Place },
    ShowAll(usize),
    Loading(usize),
    Failed(usize),
    Empty(usize),
}

impl Row {
    /// Whether the keys and the pointer stop at it.
    pub fn picks(&self) -> bool {
        matches!(self, Row::Model { .. } | Row::ShowAll(_) | Row::Failed(_))
    }
}

/// A model and the bots that run on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct InUse {
    pub choice: Choice,
    pub bots: Vec<String>,
}

impl Provider {
    pub fn count(&self) -> usize {
        self.models.len()
    }

    pub fn first(&self) -> usize {
        self.models.start
    }
}

impl Catalog {
    pub fn read(
        profiles: &[ProviderProfileSummary],
        models: &HashMap<String, Vec<AvailableModel>>,
        failed: &HashSet<String>,
    ) -> Self {
        let mut catalog = Self::default();
        for (provider, profile) in profiles.iter().enumerate() {
            let from = catalog.models.len();
            let listed = models.get(&profile.id);
            for model in listed.into_iter().flatten() {
                let label = model.label();
                let mut also = format!("{} {}", model.id, profile.name);
                if model.is_free() {
                    also.push_str(" free");
                }
                catalog.models.push(Model {
                    provider,
                    name: Words::of(&label),
                    also: Words::of(&also),
                    label: label.into(),
                    about: model.description.as_deref().and_then(first_sentence),
                    is_free: model.is_free(),
                    released_at: model.released(),
                    id: model.id.clone(),
                });
            }
            catalog.providers.push(Provider {
                id: profile.id.clone(),
                name: profile.name.clone().into(),
                kind: profile.provider_kind.clone(),
                loaded: match listed {
                    Some(_) => Loaded::Yes,
                    None if failed.contains(&profile.id) => Loaded::Failed,
                    None => Loaded::NotYet,
                },
                default_model: profile.default_model.clone(),
                models: from..catalog.models.len(),
            });
        }
        catalog
    }

    pub fn choice(&self, model: usize) -> Choice {
        let model = &self.models[model];
        (self.providers[model.provider].id.clone(), model.id.clone())
    }

    fn find(&self, (provider, model): &Choice) -> Option<usize> {
        let provider = self.providers.iter().find(|p| &p.id == provider)?;
        provider
            .models
            .clone()
            .find(|&ix| &self.models[ix].id == model)
    }

    /// The whole list. `opened` holds the providers whose long catalog the user unfolded.
    pub fn rows(
        &self,
        in_use: &[InUse],
        chosen: Option<&Choice>,
        opened: &HashSet<String>,
    ) -> Vec<Row> {
        let chosen = chosen.and_then(|choice| self.find(choice));
        let mut rows = Vec::new();
        for (ix, provider) in self.providers.iter().enumerate() {
            rows.push(Row::Provider(ix));
            match provider.loaded {
                Loaded::NotYet => rows.push(Row::Loading(ix)),
                Loaded::Failed => rows.push(Row::Failed(ix)),
                Loaded::Yes if provider.models.is_empty() => rows.push(Row::Empty(ix)),
                Loaded::Yes => {
                    let folded =
                        provider.models.len() > FOLD_OVER && !opened.contains(&provider.id);
                    let shown = if folded {
                        self.first_few(provider, chosen)
                    } else {
                        provider.models.clone().collect()
                    };
                    rows.extend(shown.into_iter().map(|model| Row::Model {
                        model,
                        place: Place::Provider,
                    }));
                    if folded {
                        rows.push(Row::ShowAll(ix));
                    }
                }
            }
        }
        if rows.len() <= SHORT_LIST {
            return rows;
        }
        let mut in_use: Vec<Row> = in_use
            .iter()
            .filter_map(|used| self.find(&used.choice))
            .map(|model| Row::Model {
                model,
                place: Place::InUse,
            })
            .collect();
        if !in_use.is_empty() {
            in_use.insert(0, Row::InUse);
            rows.splice(0..0, in_use);
        }
        rows
    }

    /// Of a long catalog: what the bot runs on, the provider's default, then what came out last.
    fn first_few(&self, provider: &Provider, chosen: Option<usize>) -> Vec<usize> {
        let mut models: Vec<usize> = provider.models.clone().collect();
        models.sort_by_key(|&ix| {
            let model = &self.models[ix];
            (
                chosen != Some(ix),
                model.id != provider.default_model,
                Reverse(model.released_at),
            )
        });
        models.truncate(A_FEW);
        models
    }

    /// The models that answer to every word of `query`, the likeliest first. One that bots use
    /// goes before its equals, then the newer version; `spent` providers have no quota left.
    pub fn search(&self, query: &str, in_use: &[InUse], spent: &[String]) -> Vec<Row> {
        let query = Words::of(query);
        let in_use: Vec<usize> = in_use
            .iter()
            .filter_map(|used| self.find(&used.choice))
            .collect();
        let mut found: Vec<_> = self
            .models
            .iter()
            .enumerate()
            .filter_map(|(ix, model)| {
                let near = model.nearness(&query)?;
                let spent = spent.contains(&self.providers[model.provider].id);
                let version = Reverse(model.name.version());
                Some(((near, spent, !in_use.contains(&ix), version, ix), ix))
            })
            .collect();
        found.sort_unstable_by(|(left, _), (right, _)| left.cmp(right));
        found
            .into_iter()
            .map(|(_, model)| Row::Model {
                model,
                place: Place::Found,
            })
            .collect()
    }
}

impl Model {
    /// How well it answers a search, the best first: by its name in one run, by words of its
    /// name, or by what else it answers to.
    fn nearness(&self, query: &Words) -> Option<u8> {
        if query.words.is_empty() {
            return None;
        }
        if self.name.runs_with(query) {
            return Some(0);
        }
        let known = |word: &String, words: &Words| words.words.iter().any(|w| w.starts_with(word));
        if query.words.iter().all(|word| known(word, &self.name)) {
            return Some(1);
        }
        if query
            .words
            .iter()
            .all(|word| known(word, &self.name) || known(word, &self.also))
        {
            return Some(2);
        }
        self.also.runs_with(query).then_some(3)
    }
}

/// The models that bots run on, with `bot`'s own first and then by how many use each.
pub(super) fn models_in_use(
    agents: &[AgentSummary],
    bot: &str,
    default_profile: Option<&str>,
    name: impl Fn(&AgentSummary) -> String,
) -> Vec<InUse> {
    let mut in_use: Vec<InUse> = Vec::new();
    let mut agents: Vec<&AgentSummary> = agents.iter().collect();
    agents.sort_by_key(|agent| !agent.matches_id(bot));
    for agent in agents {
        let Some(choice) = choice_of(agent, default_profile) else {
            continue;
        };
        match in_use.iter_mut().find(|used| used.choice == choice) {
            Some(used) => used.bots.push(name(agent)),
            None => in_use.push(InUse {
                choice,
                bots: vec![name(agent)],
            }),
        }
    }
    if let Some((_, others)) = in_use.split_first_mut() {
        others.sort_by_key(|used| Reverse(used.bots.len()));
    }
    in_use.truncate(A_FEW);
    in_use
}

/// What a bot runs on: the model saved for it, or the one it resolves to.
pub(super) fn choice_of(agent: &AgentSummary, default_profile: Option<&str>) -> Option<Choice> {
    let set = |value: &Option<String>| value.clone().filter(|v| !v.trim().is_empty());
    let model = set(&agent.model).or_else(|| set(&agent.resolved_model))?;
    let profile = set(&agent.profile_id).or_else(|| default_profile.map(str::to_owned))?;
    Some((profile, model))
}

/// Who runs on a model, short enough to stand beside its name.
pub(super) fn bots_line(bots: &[String]) -> String {
    match bots {
        [] => String::new(),
        [one] => one.clone(),
        [one, other] => format!("{one}, {other}"),
        [one, others @ ..] => format!("{one} and {} more", others.len()),
    }
}

fn first_sentence(text: &str) -> Option<SharedString> {
    let text = text.trim();
    let line = text.lines().next()?.trim();
    let end = line.find(". ").unwrap_or(line.len());
    let sentence = line[..end].trim_end_matches('.');
    if sentence.is_empty() {
        return None;
    }
    if sentence.chars().count() <= ABOUT_LETTERS {
        return Some(sentence.to_owned().into());
    }
    let cut: String = sentence.chars().take(ABOUT_LETTERS).collect();
    let cut = cut.rsplit_once(' ').map_or(cut.as_str(), |(cut, _)| cut);
    Some(format!("{cut}…").into())
}

/// The words of a name or of a search, lower case. Letters and numbers are words apart, and the
/// parts of a version one word, so "claude-opus-5-5", "Opus 5.5" and "opus5.5" share theirs.
#[derive(Debug, Default, PartialEq, Eq)]
struct Words {
    words: Vec<String>,
    /// All of them in one run, with nothing between, and where in it each begins.
    run: String,
    begins: Vec<usize>,
}

impl Words {
    fn of(text: &str) -> Self {
        let letters: Vec<char> = text.to_lowercase().chars().collect();
        let kind = |at: usize| {
            letters.get(at).and_then(|c| match c {
                c if c.is_ascii_digit() => Some('0'),
                c if c.is_alphanumeric() => Some('a'),
                _ => None,
            })
        };
        // A model's size ("70b"), a date and a count are no part of a version.
        let part_of_version = |from: usize, to: usize| to - from <= 2 && kind(to) != Some('a');
        let mut found = Self::default();
        let mut at = 0;
        // Where the number before ended, when another part may follow it.
        let mut version_until = None;
        while at < letters.len() {
            let Some(of_kind) = kind(at) else {
                at += 1;
                continue;
            };
            let from = at;
            while kind(at) == Some(of_kind) {
                at += 1;
            }
            let word: String = letters[from..at].iter().collect();
            let is_part = of_kind == '0' && part_of_version(from, at);
            let joins = is_part
                && version_until.is_some_and(|until: usize| {
                    until + 1 == from && matches!(letters[until], '.' | '-')
                });
            version_until = is_part.then_some(at);
            if joins && let Some(version) = found.words.last_mut() {
                version.push('.');
                version.push_str(&word);
            } else {
                found.begins.push(found.run.len());
                found.words.push(word.clone());
            }
            found.run.push_str(&word);
        }
        found
    }

    /// Whether `query` reads on from the beginning of one of the words.
    fn runs_with(&self, query: &Words) -> bool {
        self.begins
            .iter()
            .any(|&from| self.run[from..].starts_with(&query.run))
    }

    /// The first number, as numbers: newer is greater, and none is the least.
    fn version(&self) -> Vec<u32> {
        self.words
            .iter()
            .find(|word| word.starts_with(|c: char| c.is_ascii_digit()))
            .map(|word| {
                word.split('.')
                    .filter_map(|part| part.parse().ok())
                    .collect()
            })
            .unwrap_or_default()
    }
}
