use chrono::DateTime;
use rho_protocol::{
    UsageBucket, UsageHistoryReadResponse, UsageProvider, UsageSessions, UsageTokens,
};

use super::{Activity, Count, Provider, Range, Report, Series};
use crate::Mark;

impl Report {
    pub(crate) fn validated(range: Range, response: UsageHistoryReadResponse) -> Option<Self> {
        let end = *response.edges_ms.last()?;
        if range.period().edges_ms(end)? != response.edges_ms {
            return None;
        }
        let grid = super::Grid(
            response
                .edges_ms
                .into_iter()
                .map(DateTime::from_timestamp_millis)
                .collect::<Option<_>>()?,
        );
        let mut report = Self::empty(grid);
        let mut groups = Count::default();
        for series in response.providers {
            let provider = Provider::new(series.provider)?;
            if series.buckets.len() + 1 != report.grid.edges().len()
                || report.providers.contains_key(&provider.id)
            {
                return None;
            }
            let points = series
                .buckets
                .into_iter()
                .map(activity)
                .collect::<Option<Vec<_>>>()?;
            let requests = points.iter().map(|p| p.requests).sum::<u128>();
            let sessions = Count::from(series.sessions);
            if requests == 0
                || sessions.known + sessions.missing > requests
                || (sessions.known == 0) != (sessions.missing == requests)
                || sessions.known > u128::from(response.sessions.distinct)
            {
                return None;
            }
            groups += sessions;
            report.providers.insert(
                provider.id,
                Series {
                    provider,
                    sessions,
                    points,
                },
            );
        }
        report.sessions = response.sessions.into();
        (groups.missing == report.sessions.missing && report.sessions.known <= groups.known)
            .then_some(report)
    }
}

impl From<UsageSessions> for Count {
    fn from(value: UsageSessions) -> Self {
        Self {
            known: value.distinct.into(),
            missing: value.missing_requests.into(),
        }
    }
}

fn activity(bucket: UsageBucket) -> Option<Activity> {
    let requests = u128::from(bucket.requests);
    let cost = bucket.cost;
    let counts = [
        cost.reported_requests,
        cost.estimated_requests,
        cost.unpriced_requests,
        cost.local_requests,
    ];
    if counts.into_iter().map(u128::from).sum::<u128>() != requests
        || cost.incomplete_estimates > cost.estimated_requests
        || cost.borrowed_estimates > cost.estimated_requests
        || (cost.reported_requests == 0 && cost.reported_usd_micros != 0)
        || (cost.estimated_requests == 0 && cost.estimated_usd_micros != 0)
    {
        return None;
    }
    let tokens = |value: UsageTokens| {
        (value.missing_requests <= bucket.requests
            && (value.missing_requests < bucket.requests || value.tokens == 0))
            .then_some(Count {
                known: value.tokens.into(),
                missing: value.missing_requests.into(),
            })
    };
    let total = tokens(bucket.total)?;
    let split = [
        tokens(bucket.input)?,
        tokens(bucket.output)?,
        tokens(bucket.cache_read)?,
        tokens(bucket.cache_write)?,
    ];
    if split.iter().any(|count| count.missing < total.missing) {
        return None;
    }
    Some(Activity {
        requests,
        reported: cost.reported_usd_micros.into(),
        estimated: cost.estimated_usd_micros.into(),
        unpriced: cost.unpriced_requests.into(),
        incomplete: cost.incomplete_estimates.into(),
        borrowed: cost.borrowed_estimates.into(),
        tokens: total,
        split,
    })
}

impl Provider {
    pub(super) fn new(id: UsageProvider) -> Option<Self> {
        use UsageProvider as P;
        let (label, mark) = match id {
            P::Ollama => ("Ollama", Some(Mark::Ollama)),
            P::OllamaCloud => ("Ollama Cloud", Some(Mark::Ollama)),
            P::OpenAi => ("OpenAI", Some(Mark::OpenAi)),
            P::OpenAiCodex => ("OpenAI Codex", Some(Mark::Codex)),
            P::Anthropic => ("Anthropic", Some(Mark::Anthropic)),
            P::Google => ("Google", Some(Mark::Gemini)),
            P::GithubCopilot => ("GitHub Copilot", Some(Mark::GithubCopilot)),
            P::Xai => ("xAI", Some(Mark::Xai)),
            P::Moonshot => ("Moonshot", Some(Mark::Moonshot)),
            P::Poolside => ("Poolside", Some(Mark::Poolside)),
            P::OpenRouter => ("OpenRouter", Some(Mark::OpenRouter)),
            P::KimiCode => ("Kimi Code", Some(Mark::Kimi)),
            P::QwenTokenPlan => ("Qwen Token Plan", Some(Mark::Qwen)),
            P::Meta => ("Meta", Some(Mark::Meta)),
            P::OpenCodeGo => ("OpenCode Go", Some(Mark::OpenCode)),
            P::OpenCode => ("OpenCode", Some(Mark::OpenCode)),
            P::MiniMax => ("MiniMax", Some(Mark::Minimax)),
            P::TypeSafe => ("TypeSafe", Some(Mark::TypeSafe)),
            P::Mistral => ("Mistral", Some(Mark::Mistral)),
            P::Other => ("Other", None),
            _ => return None,
        };
        Some(Self { id, label, mark })
    }
}
