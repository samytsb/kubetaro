//! The notifications of the new problems, on the engine thread: the rule of
//! [`crate::issue_news`] over the open issues of the engine.

use std::sync::Arc;

use kd_api::UnixMillis;
use kd_core::engine::Engine;

use crate::issue_news::{IssueNews, IssueNotifier};

/// Looks at the open issues and tells the notifier the new ones.
#[derive(Debug)]
pub(crate) struct NewsTeller {
    notifier: Option<Arc<dyn IssueNotifier>>,
    news: IssueNews,
}

impl NewsTeller {
    /// Nothing is looked at without a notifier.
    pub(crate) fn new(notifier: Option<Arc<dyn IssueNotifier>>) -> Self {
        NewsTeller {
            notifier,
            news: IssueNews::default(),
        }
    }

    /// One tick. Without a connection the issues are those of the cache: nothing new can
    /// come from them. `loaded`: the lists are complete.
    pub(crate) fn tick(&mut self, engine: &Engine, connected: bool, loaded: bool, now: UnixMillis) {
        let Some(notifier) = &self.notifier else {
            return;
        };
        if !connected || !self.news.due(now) {
            return;
        }
        let news = self
            .news
            .look(engine.open_issues(), loaded, notifier.listening(), now);
        if !news.is_empty() {
            tracing::info!(issues = news.len(), "new issues announced");
            notifier.notify(news, now);
        }
    }

    /// The engine moved to another partition.
    pub(crate) fn learn_again(&mut self) {
        self.news.learn_again();
    }
}
