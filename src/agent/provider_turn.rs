//! Provider-turn normalization and attempt safety.
//!
//! Each logical turn has a UUID-scoped chain; retries publish new attempt IDs.
//! Only transient failures retry, with bounded cancellation-aware backoff.
//! Once visible output starts, the adapter emits supersession and returns a
//! typed interruption rather than replaying an ambiguous stream. It reuses
//! the selected provider and request; fallback switching is not a production
//! turn-path behavior.

use super::r#loop::AgentLoop;
use crate::agent::provider_qualification::InferenceCredentialOutcome;
use crate::bus::events::AppEvent;
use crate::config::schema::{ProviderTimeout, ResolvedProviderTimeout};
use crate::error::{AppError, ProviderError};
use crate::provider::{ChatEvent, ChatRequest, RetryContext, RetryDisposition};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Adapter-owned entry point for provider streaming, retries, and normalized
/// chat events. The turn driver does not need to know wire compatibility
/// details; it consumes the canonical event stream.
///
/// The retry loop consumes the caller's [`RetryContext`] rather than
/// an independent budget. Provider caps remain lower ceilings; a caller chain
/// with fewer remaining attempts narrows this loop, and nested layers can
/// never replenish it.
pub(super) struct ProviderTurnAdapter;

impl ProviderTurnAdapter {
    /// Legacy single-chain entry point. Preserved for callers that have
    /// not yet threaded a parent [`RetryContext`](crate::provider::RetryContext).
    #[allow(dead_code)]
    pub(super) async fn receive(
        loop_: &mut AgentLoop,
        request: &ChatRequest,
    ) -> Result<Vec<ChatEvent>, AppError> {
        stream_with_retry(loop_, request, None).await
    }

    pub(super) async fn receive_with_retry_context(
        loop_: &mut AgentLoop,
        request: &mut ChatRequest,
        retry: Option<RetryContext>,
    ) -> Result<Vec<ChatEvent>, AppError> {
        let first = stream_with_retry_inner(loop_, request, retry).await;
        let result = match first {
            Err(error) => {
                if let Some(provider_context_limit) = provider_context_limit(&error) {
                    let model_profile =
                        crate::model_profile::ModelProfileResolver::new(&loop_.services.config)
                            .resolve_for_provider(
                                Some(loop_.services.provider.id()),
                                &request.model,
                            );
                    let fits = loop_
                        .compact_after_provider_context_overflow(
                            request,
                            &model_profile,
                            provider_context_limit,
                        )
                        .await;
                    if !fits {
                        Err(error)
                    } else {
                        // The provider rejected the old context. This one
                        // bounded remediation attempt sends a changed request;
                        // provider admission still enforces the caller's cap.
                        stream_with_retry_inner(
                            loop_,
                            request,
                            Some(RetryContext::without_deadline(1)),
                        )
                        .await
                    }
                } else {
                    Err(error)
                }
            }
            Ok(events) => Ok(events),
        };
        report_credential_outcome(loop_, &result);
        result
    }
}

const BASE_RETRY_DELAY: Duration = Duration::from_secs(1);
const MAX_RETRY_DELAY: Duration = Duration::from_secs(30);
/// Defensive ceiling for a configured wait. Values above this are clamped so
/// a timer deadline never overflows, not treated as a total request deadline.
const MAX_PROVIDER_WAIT: Duration = Duration::from_secs(365 * 24 * 60 * 60);

fn provider_timeout_bounds(loop_: &AgentLoop) -> ResolvedProviderTimeout {
    let provider_id = loop_.services.provider.id();
    loop_
        .services
        .config
        .provider
        .as_ref()
        .and_then(|providers| providers.get(provider_id))
        .and_then(|provider| provider.timeout.as_ref())
        .map(ProviderTimeout::resolve)
        .unwrap_or_default()
}

fn stream_idle_timeout(
    decoded_event_count: u64,
    bounds: &ResolvedProviderTimeout,
) -> Option<Duration> {
    if decoded_event_count == 0 {
        bounds.first_event
    } else {
        bounds.idle
    }
}

fn bounded_wait(bound: Option<Duration>) -> Option<Duration> {
    bound.map(|duration| duration.min(MAX_PROVIDER_WAIT))
}

async fn stream_with_retry(
    loop_: &mut AgentLoop,
    request: &ChatRequest,
    retry: Option<RetryContext>,
) -> Result<Vec<ChatEvent>, AppError> {
    let result = stream_with_retry_inner(loop_, request, retry).await;
    // The terminal outcome of a real inference request is the first and
    // only genuinely authenticated signal a connection produces for providers
    // whose catalog discovery cannot validate a credential. Reporting is
    // derived from the typed error class, revision-scoped on the writer side,
    // and never blocks or retries the turn.
    report_credential_outcome(loop_, &result);
    result
}

/// Return a provider's explicit hard context maximum for a rejected request.
/// Other invalid requests remain permanent and are never automatically
/// retried.
fn provider_context_limit(error: &AppError) -> Option<usize> {
    let AppError::Provider(ProviderError::Api { message, .. }) = error else {
        return None;
    };
    let lowered = message.to_ascii_lowercase();
    let marker = ["maximum context length is ", "maximum context window is "]
        .iter()
        .find_map(|marker| lowered.find(marker).map(|index| index + marker.len()))
        .or_else(|| {
            // OpenCode Go forwards the upstream DeepSeek error as:
            // `context_length_exceeded ... Input too long: X input tokens, limit is Y for this model`.
            // Only accept this generic `limit is` form when the message also
            // identifies a context-length rejection, so unrelated API limits
            // cannot trigger a context rewrite and replay.
            (lowered.contains("context_length_exceeded") || lowered.contains("input too long"))
                .then(|| {
                    lowered
                        .find("limit is ")
                        .map(|index| index + "limit is ".len())
                })
                .flatten()
        })?;
    let digits: String = lowered[marker..]
        .chars()
        .take_while(|ch| ch.is_ascii_digit())
        .collect();
    let limit = digits.parse::<usize>().ok()?;
    (limit > 0 && limit <= 16_777_216).then_some(limit)
}

/// Feed the terminal credential implication of this turn into connection
/// qualification. A no-op when the turn is not bound to a durable connection.
fn report_credential_outcome(loop_: &AgentLoop, result: &Result<Vec<ChatEvent>, AppError>) {
    let Some(observer) = loop_.services.credential_observer.as_ref() else {
        return;
    };
    let outcome = match result {
        // A completed provider request is an authenticated success: the
        // credential was accepted to produce output.
        Ok(_) => InferenceCredentialOutcome::Authenticated,
        Err(error) => InferenceCredentialOutcome::from_error(error),
    };
    observer.observe(outcome);
}

async fn stream_with_retry_inner(
    loop_: &mut AgentLoop,
    request: &ChatRequest,
    retry: Option<RetryContext>,
) -> Result<Vec<ChatEvent>, AppError> {
    let session_id = loop_.session_id.clone();
    // Logical provider/model identity for diagnostics only. Credentials and
    // request URLs are never logged here.
    let provider_name = loop_.services.provider.name().to_string();
    let model_name = request.model.clone();
    let mut last_err: Option<AppError> = None;
    // A schema compatibility downgrade is request-only and may happen once
    // only after a typed pre-response rejection. It never changes the
    // provider, model, messages, or tool authority surface.
    let mut attempt_request = request.clone();
    let mut deferred_schema_downgraded = false;

    let bounds = provider_timeout_bounds(loop_);
    // Bind to the caller chain when present; otherwise fall back to the
    // provider-local chain. Provider inference is attempt-bounded only:
    // any passed wall-clock deadline is cleared, and a parent budget can
    // only narrow the attempt count.
    let mut chain = retry.unwrap_or_else(RetryContext::for_provider_inference);
    chain.clear_deadline();
    let chain_id = chain.chain_id().as_str().to_string();
    let effective_max = bounds.retry_attempts.min(chain.attempts_remaining().max(1)) as usize;

    let ledger = open_ledger_turn(loop_).await;

    for attempt_index in 0..effective_max {
        if is_cancelled(loop_) {
            tracing::info!(
                session_id = %session_id,
                attempt_index,
                "provider turn cancelled before attempt"
            );
            return Err(cancelled_error());
        }
        let attempt_id = new_attempt_id();
        crate::bus::global::GlobalEventBus::publish(AppEvent::ProviderAttemptStarted {
            session_id: session_id.clone(),
            attempt_id: attempt_id.clone(),
            attempt_index,
        });

        match stream_once(
            loop_,
            &attempt_request,
            &attempt_id,
            attempt_index,
            ledger.as_ref(),
            &bounds,
        )
        .await
        {
            Ok((events, _visible)) => {
                tracing::debug!(
                    session_id = %session_id,
                    chain_id = %chain_id,
                    provider = %provider_name,
                    model = %model_name,
                    attempt_id = %attempt_id,
                    attempt_index,
                    attempts_consumed = chain.attempts_consumed() + 1,
                    "provider attempt succeeded"
                );
                return Ok(events);
            }
            Err((error, visible_output)) => {
                let disposition = provider_disposition(&error);
                let error_class = provider_error_class(&error);
                let retryable = matches!(disposition, RetryDisposition::Transient);

                if !visible_output
                    && !deferred_schema_downgraded
                    && has_deferred_tools(&attempt_request)
                    && is_deferred_schema_rejection(&error)
                {
                    if is_cancelled(loop_) {
                        publish_attempt_failed(
                            &session_id,
                            &attempt_id,
                            attempt_index,
                            &error_class,
                            false,
                            false,
                        );
                        return Err(cancelled_error());
                    }
                    chain.consume_one();
                    if attempt_index + 1 >= effective_max || chain.attempts_remaining() == 0 {
                        publish_attempt_failed(
                            &session_id,
                            &attempt_id,
                            attempt_index,
                            &error_class,
                            false,
                            false,
                        );
                        return Err(error);
                    }
                    strip_deferred_tool_flags(&mut attempt_request);
                    deferred_schema_downgraded = true;
                    publish_attempt_failed(
                        &session_id,
                        &attempt_id,
                        attempt_index,
                        &error_class,
                        false,
                        true,
                    );
                    tracing::info!(
                        session_id = %session_id,
                        provider = %provider_name,
                        model = %model_name,
                        attempt_id = %attempt_id,
                        attempt_index,
                        "provider rejected deferred tool schema before output; retrying once without deferral"
                    );
                    continue;
                }

                if is_cancelled(loop_) {
                    publish_attempt_failed(
                        &session_id,
                        &attempt_id,
                        attempt_index,
                        &error_class,
                        visible_output,
                        false,
                    );
                    tracing::info!(
                        session_id = %session_id,
                        provider = %provider_name,
                        model = %model_name,
                        attempt_id = %attempt_id,
                        attempt_index,
                        error_class = %error_class,
                        "provider turn cancelled; no further attempt"
                    );
                    return Err(cancelled_error());
                }

                // Visible-output gate: never silently replay after visible
                // output. Mark the attempt superseded and stop with a typed
                // interruption that carries the attempt identity. The
                // partial `events` buffer was already discarded by
                // `stream_once`, so no abandoned tool call is executed.
                if visible_output {
                    crate::bus::global::GlobalEventBus::publish(
                        AppEvent::ProviderAttemptSuperseded {
                            session_id: session_id.clone(),
                            attempt_id: attempt_id.clone(),
                            attempt_index,
                            reason: format!(
                                "interrupted after visible output ({error_class}); \
                                 not retried to avoid merging generations"
                            ),
                        },
                    );
                    publish_attempt_failed(
                        &session_id,
                        &attempt_id,
                        attempt_index,
                        &error_class,
                        true,
                        false,
                    );
                    tracing::warn!(
                        session_id = %session_id,
                        provider = %provider_name,
                        model = %model_name,
                        attempt_id = %attempt_id,
                        attempt_index,
                        error_class = %error_class,
                        retryable,
                        "provider attempt interrupted after visible output; superseded without replay"
                    );
                    return Err(AppError::Provider(ProviderError::Stream(format!(
                        "provider stream interrupted after visible output \
                         (attempt {attempt_id}, class {error_class}); \
                         not retried to avoid merging generations: {error}"
                    ))));
                }

                // Consume the shared chain for every failed attempt,
                // including the terminal one, so nested layers observe the
                // same attempt bound. Cancellation wins over backoff.
                chain.consume_one();
                let attempts_left =
                    (effective_max - attempt_index - 1).min(chain.attempts_remaining() as usize);
                if retryable && attempts_left > 0 {
                    let hint = provider_retry_after(&error);
                    let delay = retry_delay(attempt_index, hint);
                    publish_attempt_failed(
                        &session_id,
                        &attempt_id,
                        attempt_index,
                        &error_class,
                        false,
                        true,
                    );
                    tracing::info!(
                        session_id = %session_id,
                        provider = %provider_name,
                        model = %model_name,
                        attempt_id = %attempt_id,
                        attempt_index,
                        error_class = %error_class,
                        delay_ms = delay.as_millis() as u64,
                        attempts_left,
                        "provider attempt failed before visible output; retrying"
                    );
                    last_err = Some(error);
                    if sleep_cancellable(loop_, delay).await {
                        tracing::info!(
                            session_id = %session_id,
                            attempt_id = %attempt_id,
                            "provider turn cancelled during backoff"
                        );
                        return Err(cancelled_error());
                    }
                    continue;
                }

                publish_attempt_failed(
                    &session_id,
                    &attempt_id,
                    attempt_index,
                    &error_class,
                    visible_output,
                    false,
                );
                tracing::warn!(
                    session_id = %session_id,
                    chain_id = %chain_id,
                    provider = %provider_name,
                    model = %model_name,
                    attempt_id = %attempt_id,
                    attempt_index,
                    error_class = %error_class,
                    retryable,
                    attempts_consumed = chain.attempts_consumed(),
                    "provider attempt failed terminally"
                );
                return Err(error);
            }
        }
    }

    Err(last_err.unwrap_or_else(|| AppError::Provider(ProviderError::RateLimit)))
}

/// Short random attempt identity, stable for exactly one replay.
/// Nested under the loop's session/turn; concurrent turns generate
/// independent IDs.
fn new_attempt_id() -> String {
    let id = uuid::Uuid::new_v4().to_string();
    id[..8].to_string()
}

fn is_cancelled(loop_: &AgentLoop) -> bool {
    loop_.cancel_rx.as_ref().is_some_and(|rx| *rx.borrow())
}

fn cancelled_error() -> AppError {
    AppError::Cancelled
}

fn provider_disposition(error: &AppError) -> RetryDisposition {
    match error {
        AppError::Provider(p) => p.retry_disposition(),
        _ => RetryDisposition::Permanent,
    }
}

fn provider_error_class(error: &AppError) -> String {
    match error {
        AppError::Provider(p) => p.error_class().to_string(),
        _ => "non_provider".to_string(),
    }
}

fn provider_retry_after(error: &AppError) -> Option<Duration> {
    match error {
        AppError::Provider(p) => p.retry_after(),
        _ => None,
    }
}

fn has_deferred_tools(request: &ChatRequest) -> bool {
    request
        .tools
        .as_ref()
        .is_some_and(|tools| tools.iter().any(|tool| tool.defer_loading.is_some()))
}

fn strip_deferred_tool_flags(request: &mut ChatRequest) {
    if let Some(tools) = request.tools.as_mut() {
        for tool in tools {
            tool.defer_loading = None;
        }
    }
}

fn is_deferred_schema_rejection(error: &AppError) -> bool {
    let AppError::Provider(ProviderError::Api { code, message, .. }) = error else {
        return false;
    };
    if code.parse::<u16>().ok() != Some(400) {
        return false;
    }
    let message = message.to_ascii_lowercase();
    // Two distinct rejections name the deferral, and the retry answers both
    // the same way — drop the deferral flags and send the request once more:
    //
    // - the endpoint does not recognise the `defer_loading` field at all
    //   ("unsupported field defer_loading in tool definition");
    // - the endpoint recognises it but requires the discovery tool to
    //   accompany a deferred set ("deferred tools require tools.tool_search").
    //
    // The second is not a schema defect — the request is well-formed — and it
    // is what a resolved surface that filtered `tool_search` out produces.
    // It is matched here rather than prevented at the preparation layer,
    // because the retry is what keeps the authorized tool set unchanged: a
    // preparation-layer refusal would have to widen the first request's tool
    // surface, which is a different decision and would defeat the
    // "without changing authorized tools" property this path owns.
    let unknown_field = message.contains("defer_loading")
        && [
            "unsupported",
            "unknown",
            "unrecognized",
            "not allowed",
            "invalid",
        ]
        .iter()
        .any(|marker| message.contains(marker));
    let requires_discovery_tool = message.contains("defer")
        && message.contains("tool_search")
        && ["require", "need", "missing", "must"]
            .iter()
            .any(|marker| message.contains(marker));
    unknown_field || requires_discovery_tool
}

fn publish_attempt_failed(
    session_id: &str,
    attempt_id: &str,
    attempt_index: usize,
    error_class: &str,
    visible_output: bool,
    will_retry: bool,
) {
    crate::bus::global::GlobalEventBus::publish(AppEvent::ProviderAttemptFailed {
        session_id: session_id.to_string(),
        attempt_id: attempt_id.to_string(),
        attempt_index,
        error_class: error_class.to_string(),
        visible_output,
        will_retry,
    });
}

struct LedgerTurn {
    store: crate::session::request_ledger::TurnRequestLedgerStore,
    session_id: String,
    turn_index: i64,
    /// The compiled prompt's section digests for the loop this turn runs on.
    /// Threaded from the compile site so the seam never recompiles the prompt.
    section_digests: Option<std::collections::BTreeMap<String, String>>,
}

async fn open_ledger_turn(loop_: &AgentLoop) -> Option<LedgerTurn> {
    let pool = loop_.services.todo_pool.clone()?;
    let store = crate::session::request_ledger::TurnRequestLedgerStore::new(pool);
    match store.next_turn_index(&loop_.session_id).await {
        Ok(turn_index) => Some(LedgerTurn {
            store,
            session_id: loop_.session_id.clone(),
            turn_index,
            section_digests: loop_.prompt_section_digests().cloned(),
        }),
        Err(error) => {
            tracing::warn!(
                session_id = %loop_.session_id,
                error = %error,
                "request ledger turn index unavailable; this turn records no attempt"
            );
            None
        }
    }
}

fn ledger_effort(request: &ChatRequest) -> Option<String> {
    if let Some(effort) = request.reasoning_effort.as_deref() {
        return Some(effort.to_string());
    }
    if let Some(budget) = request.thinking_budget {
        return Some(format!("thinking_budget:{budget}"));
    }
    if request.context.reasoning == Default::default() {
        return None;
    }
    Some(format!("control:{:?}", request.context.reasoning))
}

async fn ledger_open_attempt(
    ledger: &LedgerTurn,
    request: &ChatRequest,
    attempt_index: usize,
    attempt_id: &str,
) -> Option<String> {
    let system_digest = crate::context::tool_hash::system_prompt_digest(request);
    let tools_digest =
        crate::context::tool_definitions_hash(request.tools.as_deref().unwrap_or(&[]));
    let message_digest = crate::context::tool_hash::message_range_digest(&request.messages);
    let effort = ledger_effort(request);
    let attempt = crate::session::request_ledger::TurnRequestAttempt {
        session_id: &ledger.session_id,
        turn_index: ledger.turn_index,
        attempt_index: attempt_index as i64,
        attempt_id,
        model: &request.model,
        effort: effort.as_deref(),
        system_digest: &system_digest,
        tools_digest: &tools_digest,
        message_digest: &message_digest,
        message_count: request.messages.len() as i64,
        section_digests: ledger.section_digests.as_ref(),
    };
    match ledger.store.record_attempt(attempt).await {
        Ok(id) => Some(id),
        Err(error) => {
            tracing::warn!(
                session_id = %ledger.session_id,
                attempt_id = %attempt_id,
                error = %error,
                "request ledger write failed; the request proceeds without its record"
            );
            None
        }
    }
}

async fn ledger_settle_attempt(
    ledger: &LedgerTurn,
    row_id: &str,
    request: &ChatRequest,
    result: &Result<(Vec<ChatEvent>, bool), (AppError, bool)>,
) {
    use crate::session::request_ledger::TurnRequestOutcome;
    let (outcome, body) = match result {
        Ok(_) => (TurnRequestOutcome::Ok, None),
        Err((AppError::Cancelled, _)) => (TurnRequestOutcome::Cancelled, None),
        Err(_) => (
            TurnRequestOutcome::Failed,
            Some(crate::context::tool_hash::request_body_text(request)),
        ),
    };
    if let Err(error) = ledger
        .store
        .settle_attempt(row_id, outcome, body.as_deref())
        .await
    {
        tracing::warn!(
            session_id = %ledger.session_id,
            row_id = %row_id,
            error = %error,
            "request ledger outcome not recorded; the turn's result stands"
        );
    }
}

/// Deterministic pre-jitter exponential backoff ceiling for retry ordinal
/// `failed_attempt_index` (0-based index of the attempt that just failed).
/// Bounded exponential (`BASE * 2^n`, capped at [`MAX_RETRY_DELAY`]).
fn backoff_cap(failed_attempt_index: usize) -> Duration {
    let shift = failed_attempt_index.min(5) as u32;
    BASE_RETRY_DELAY
        .saturating_mul(1 << shift)
        .min(MAX_RETRY_DELAY)
}

/// Full jitter: uniform random in `[0, cap]`.
fn apply_full_jitter(cap: Duration) -> Duration {
    let cap_ms = cap.as_millis().min(u64::MAX as u128) as u64;
    let jitter_ms = rand::random::<u64>() % cap_ms.saturating_add(1);
    Duration::from_millis(jitter_ms)
}

/// Full-jitter backoff floored by a bounded server Retry-After hint.
/// Exponential backoff stays capped at [`MAX_RETRY_DELAY`]; Retry-After is
/// honored up to [`crate::provider::MAX_RETRY_AFTER_HINT`].
fn retry_delay(failed_attempt_index: usize, hint: Option<Duration>) -> Duration {
    let jittered = apply_full_jitter(backoff_cap(failed_attempt_index));
    match hint {
        Some(hint) => jittered.max(hint.min(crate::provider::MAX_RETRY_AFTER_HINT)),
        None => jittered,
    }
}

/// Outcome of waiting on one provider-stream event, its idle bound and
/// cancellation.
enum ProviderStreamWait<T> {
    Ready(T),
    IdleExpired,
    Cancelled,
}

async fn wait_for_cancel(cancel_rx: &mut Option<tokio::sync::watch::Receiver<bool>>) {
    let Some(rx) = cancel_rx.as_mut() else {
        std::future::pending::<()>().await;
        return;
    };
    loop {
        if *rx.borrow() {
            return;
        }
        if rx.changed().await.is_err() {
            return;
        }
    }
}

async fn wait_with_optional_bound<F: std::future::Future>(
    future: F,
    bound: Option<Duration>,
) -> Option<F::Output> {
    match bound {
        Some(duration) => tokio::time::timeout(duration, future).await.ok(),
        None => Some(future.await),
    }
}

async fn next_event_with_idle_timeout<T, F>(
    next: F,
    idle_timeout: Option<Duration>,
    cancel_rx: &mut Option<tokio::sync::watch::Receiver<bool>>,
) -> ProviderStreamWait<T>
where
    F: std::future::Future<Output = T>,
{
    let idle = async {
        match idle_timeout {
            Some(duration) => tokio::time::sleep(duration).await,
            None => std::future::pending::<()>().await,
        }
    };
    tokio::pin!(next);
    tokio::pin!(idle);
    tokio::select! {
        biased;
        _ = wait_for_cancel(cancel_rx) => ProviderStreamWait::Cancelled,
        _ = &mut idle => ProviderStreamWait::IdleExpired,
        result = &mut next => ProviderStreamWait::Ready(result),
    }
}

/// Cancellation-aware sleep. Returns `true` when cancellation was observed.
async fn sleep_cancellable(loop_: &mut AgentLoop, duration: Duration) -> bool {
    if duration.is_zero() {
        return is_cancelled(loop_);
    }
    if is_cancelled(loop_) {
        return true;
    }
    tokio::select! {
        biased;
        _ = wait_for_cancel(&mut loop_.cancel_rx) => true,
        _ = tokio::time::sleep(duration) => is_cancelled(loop_),
    }
}

/// Run one streaming attempt.
///
/// Publishes `TextDelta`/`ReasoningDelta`/`ToolCallStarted` bus events as
/// they arrive (streaming UX). Returns the visible-output flag alongside
/// the outcome so the retry loop can enforce the no-replay-after-visible
/// policy. On failure the partial event buffer is discarded: the caller
/// never executes a tool from an abandoned incomplete attempt.
async fn stream_once(
    loop_: &mut AgentLoop,
    request: &ChatRequest,
    attempt_id: &str,
    attempt_index: usize,
    ledger: Option<&LedgerTurn>,
    bounds: &ResolvedProviderTimeout,
) -> Result<(Vec<ChatEvent>, bool), (AppError, bool)> {
    let ledger_row = match ledger {
        Some(ledger) => ledger_open_attempt(ledger, request, attempt_index, attempt_id).await,
        None => None,
    };
    let outcome = stream_once_inner(loop_, request, attempt_id, bounds).await;
    if let (Some(ledger), Some(row_id)) = (ledger, ledger_row.as_deref()) {
        ledger_settle_attempt(ledger, row_id, request, &outcome).await;
    }
    outcome
}

async fn stream_once_inner(
    loop_: &mut AgentLoop,
    request: &ChatRequest,
    attempt_id: &str,
    bounds: &ResolvedProviderTimeout,
) -> Result<(Vec<ChatEvent>, bool), (AppError, bool)> {
    let stream_span = tracing::info_span!(
        "provider_stream_attempt",
        session_id = %loop_.session_id,
        attempt_id = %attempt_id,
        provider = %loop_.services.provider.id(),
        model = %request.model,
    );
    let span_id = stream_span.id().map(|id| id.into_u64());
    let setup_started = Instant::now();
    tracing::debug!(
        attempt_id = %attempt_id,
        provider_span_id = ?span_id,
        "provider_stream_setup_started"
    );
    let stream = {
        let setup = tracing::Instrument::instrument(
            loop_.services.provider.stream(request),
            stream_span.clone(),
        );
        tokio::pin!(setup);
        let setup_result = tokio::select! {
            biased;
            _ = wait_for_cancel(&mut loop_.cancel_rx) => {
                return Err((cancelled_error(), false));
            }
            result = wait_with_optional_bound(setup.as_mut(), bounded_wait(bounds.setup)) => result,
        };
        let Some(result) = setup_result else {
            tracing::warn!(
                attempt_id = %attempt_id,
                provider_span_id = ?span_id,
                elapsed_ms = setup_started.elapsed().as_millis() as u64,
                stage = "response_headers",
                "provider_stream_setup_timeout"
            );
            return Err((
                AppError::Provider(ProviderError::Timeout(
                    "provider stream timeout".to_string(),
                )),
                false,
            ));
        };
        match result {
            Ok(stream) => stream,
            Err(e) => {
                let error = AppError::Provider(e);
                tracing::warn!(
                    attempt_id = %attempt_id,
                    provider_span_id = ?span_id,
                    elapsed_ms = setup_started.elapsed().as_millis() as u64,
                    stage = "response_headers",
                    error_class = %provider_error_class(&error),
                    "provider_stream_setup_failed"
                );
                return Err((error, false));
            }
        }
    };
    tracing::debug!(
        attempt_id = %attempt_id,
        provider_span_id = ?span_id,
        setup_elapsed_ms = setup_started.elapsed().as_millis() as u64,
        "provider_stream_setup_completed"
    );
    let mut events = Vec::with_capacity(64);
    let mut visible_output = false;
    let session_id_arc: Arc<str> = Arc::from(loop_.session_id.as_str());
    let model_name = request.model.clone();
    let provider_name = loop_.services.provider.name().to_string();
    let usage_store = loop_.services.usage_store.clone();
    let pricing_service = crate::util::pricing::PricingService::new();
    let session_id_string = loop_.session_id.clone();

    use futures_util::StreamExt;
    let mut stream = stream;
    let mut decoded_event_count = 0u64;
    let mut last_decoded_event_elapsed = setup_started.elapsed();
    loop {
        if is_cancelled(loop_) {
            return Err((cancelled_error(), visible_output));
        }
        let wait_started = Instant::now();
        let next_event = match next_event_with_idle_timeout(
            tracing::Instrument::instrument(stream.next(), stream_span.clone()),
            bounded_wait(stream_idle_timeout(decoded_event_count, bounds)),
            &mut loop_.cancel_rx,
        )
        .await
        {
            ProviderStreamWait::Cancelled => {
                return Err((cancelled_error(), visible_output));
            }
            ProviderStreamWait::IdleExpired => {
                tracing::warn!(
                    attempt_id = %attempt_id,
                    provider_span_id = ?span_id,
                    decoded_event_count,
                    elapsed_since_setup_ms = setup_started.elapsed().as_millis() as u64,
                    since_last_decoded_event_ms = setup_started
                        .elapsed()
                        .saturating_sub(last_decoded_event_elapsed)
                        .as_millis() as u64,
                    idle_wait_ms = wait_started.elapsed().as_millis() as u64,
                    "provider_stream_idle_timeout"
                );
                return Err((
                    AppError::Provider(ProviderError::Timeout(
                        "provider stream stalled waiting for next event".to_string(),
                    )),
                    visible_output,
                ));
            }
            ProviderStreamWait::Ready(next_event) => next_event,
        };
        let Some(event) = next_event else {
            tracing::debug!(
                attempt_id = %attempt_id,
                provider_span_id = ?span_id,
                decoded_event_count,
                "provider_stream_eof_consumed"
            );
            break;
        };
        if matches!(&event, Ok(ChatEvent::StreamActivity)) {
            tracing::trace!(
                attempt_id = %attempt_id,
                provider_span_id = ?span_id,
                "provider_stream_activity"
            );
            continue;
        }
        decoded_event_count = decoded_event_count.saturating_add(1);
        last_decoded_event_elapsed = setup_started.elapsed();
        match event {
            Ok(evt) => {
                tracing::debug!(
                    attempt_id = %attempt_id,
                    provider_span_id = ?span_id,
                    event_index = decoded_event_count,
                    event_kind = chat_event_kind(&evt),
                    elapsed_ms = last_decoded_event_elapsed.as_millis() as u64,
                    "provider_turn_event_received"
                );
                match &evt {
                    ChatEvent::TextDelta(text) => {
                        visible_output = true;
                        tracing::trace!(
                            session_id = %session_id_string,
                            attempt_id = %attempt_id,
                            delta_len = text.len(),
                            "provider attempt text delta"
                        );
                        crate::bus::global::GlobalEventBus::publish(AppEvent::TextDelta {
                            session_id: Arc::clone(&session_id_arc),
                            delta: Arc::from(text.as_str()),
                        });
                    }
                    ChatEvent::ReasoningDelta(text) => {
                        visible_output = true;
                        crate::bus::global::GlobalEventBus::publish(AppEvent::ReasoningDelta {
                            session_id: Arc::clone(&session_id_arc),
                            delta: text.to_string(),
                        });
                    }
                    ChatEvent::ToolCall(tc) => {
                        visible_output = true;
                        crate::bus::global::GlobalEventBus::publish(AppEvent::ToolCallStarted {
                            session_id: loop_.session_id.clone(),
                            tool_name: tc.name.to_string(),
                            tool_id: tc.id.to_string(),
                            arguments: tc.arguments.to_string(),
                        });
                    }
                    ChatEvent::Finish { usage, .. } => {
                        if let Some(ref store) = usage_store {
                            let session_id = loop_.usage_session_id.clone();
                            let model = model_name.clone();
                            let provider = provider_name.clone();
                            let input_tokens = usage.input_tokens as i64;
                            let output_tokens = usage.output_tokens as i64;
                            let cached_tokens = usage.cached_tokens.unwrap_or(0) as i64;
                            let cost_usd = pricing_service.calculate_cost(
                                &provider,
                                &model,
                                input_tokens,
                                output_tokens,
                                cached_tokens,
                            );
                            let timestamp = chrono::Utc::now().timestamp_millis();
                            let record = crate::session::UsageRecord {
                                id: uuid::Uuid::new_v4().to_string(),
                                session_id,
                                provider,
                                model,
                                input_tokens,
                                output_tokens,
                                cached_tokens,
                                cost_usd,
                                timestamp,
                            };
                            let store = store.clone();
                            tokio::spawn(async move {
                                if let Err(e) = store.insert(record).await {
                                    tracing::error!("failed to insert usage record: {}", e);
                                }
                            });
                        }
                        // Provider usage is a response delta. Accumulate it
                        // for goal accounting while keeping the hard limits'
                        // counters cumulative independently.
                        loop_.state.unaccounted_input_tokens = loop_
                            .state
                            .unaccounted_input_tokens
                            .saturating_add(usage.input_tokens as i64);
                        loop_.state.unaccounted_output_tokens = loop_
                            .state
                            .unaccounted_output_tokens
                            .saturating_add(usage.output_tokens as i64);
                        // Run-scoped usage accumulator: the AGGREGATE over
                        // every provider response this run saw. The failure
                        // path reports it, because the last response's usage
                        // is unreadable once the run's events are dropped.
                        // The success path keeps reporting the LAST
                        // response's usage (unchanged v1 semantics); the
                        // difference is deliberate.
                        loop_.state.run_provider_responses =
                            loop_.state.run_provider_responses.saturating_add(1);
                        if let Some(allowance_micros) = usage.provider_allowance_micros {
                            loop_.state.run_provider_allowance_micros = Some(
                                loop_
                                    .state
                                    .run_provider_allowance_micros
                                    .unwrap_or(0)
                                    .saturating_add(allowance_micros),
                            );
                        }
                        loop_.state.run_input_tokens = loop_
                            .state
                            .run_input_tokens
                            .saturating_add(usage.input_tokens);
                        loop_.state.run_output_tokens = loop_
                            .state
                            .run_output_tokens
                            .saturating_add(usage.output_tokens);
                        // The hard token cap reads this counter. It used to be
                        // initialised to zero and never assigned, so
                        // `ExecutionLimits::max_tokens` could not fire. Mirror
                        // the run accumulator the same usage report already
                        // updates instead of adding a second usage parser.
                        loop_.state.total_tokens = loop_
                            .state
                            .run_input_tokens
                            .saturating_add(loop_.state.run_output_tokens);
                        if let Some(cached) = usage.cached_tokens {
                            loop_.state.run_cached_tokens = Some(
                                loop_
                                    .state
                                    .run_cached_tokens
                                    .unwrap_or(0)
                                    .saturating_add(cached),
                            );
                        }
                        loop_.state.run_reasoning_tokens = Some(
                            loop_
                                .state
                                .run_reasoning_tokens
                                .unwrap_or(0)
                                .saturating_add(usage.reasoning_tokens),
                        );
                        // Context cache stats are now recorded once per
                        // provider response via the main loop's call to
                        // record_context_cache_stats_from_processor().
                    }
                    _ => {}
                }
                events.push(evt);
            }
            Err(e) => return Err((AppError::Provider(e), visible_output)),
        }
    }

    Ok((events, visible_output))
}

fn chat_event_kind(event: &ChatEvent) -> &'static str {
    match event {
        ChatEvent::TextDelta(_) => "text_delta",
        ChatEvent::ReasoningDelta(_) => "reasoning_delta",
        ChatEvent::StreamActivity => "stream_activity",
        ChatEvent::ToolCall(_) => "tool_call",
        ChatEvent::ToolResult { .. } => "tool_result",
        ChatEvent::Finish { .. } => "finish",
        ChatEvent::Error(_) => "error",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::schema::{Config, ProviderConfig, ProviderTimeoutPhases};
    use crate::provider::Message;
    use futures_util::{stream, StreamExt};
    use std::str::FromStr;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Instant;

    /// One scripted provider response: the events a single `stream` call emits.
    type ScriptedResponse = Vec<Result<crate::provider::ChatEvent, crate::provider::ProviderError>>;

    #[derive(Clone)]
    struct RecordingProvider {
        calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        tools_seen: std::sync::Arc<std::sync::Mutex<Vec<bool>>>,
        script: std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<ScriptedResponse>>>,
    }

    #[async_trait::async_trait]
    impl crate::provider::Provider for RecordingProvider {
        fn id(&self) -> &str {
            "provider-turn-recording"
        }

        fn name(&self) -> &str {
            "provider-turn-recording"
        }

        fn clone_box(&self) -> Box<dyn crate::provider::Provider> {
            Box::new(self.clone())
        }

        async fn stream(
            &self,
            request: &crate::provider::ChatRequest,
        ) -> Result<crate::provider::EventStream, crate::provider::ProviderError> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.tools_seen
                .lock()
                .expect("tools_seen mutex")
                .push(request.tools.is_some());
            let events = self
                .script
                .lock()
                .expect("script mutex")
                .pop_front()
                .unwrap_or_default();
            Ok(Box::pin(futures_util::stream::iter(events)))
        }

        async fn models(
            &self,
        ) -> Result<Vec<crate::provider::ModelInfo>, crate::provider::ProviderError> {
            Ok(Vec::new())
        }
    }

    fn recording_provider(
        script: Vec<Vec<Result<crate::provider::ChatEvent, crate::provider::ProviderError>>>,
    ) -> (
        RecordingProvider,
        std::sync::Arc<std::sync::atomic::AtomicUsize>,
        std::sync::Arc<std::sync::Mutex<Vec<bool>>>,
    ) {
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let tools_seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let provider = RecordingProvider {
            calls: calls.clone(),
            tools_seen: tools_seen.clone(),
            script: std::sync::Arc::new(std::sync::Mutex::new(script.into())),
        };
        (provider, calls, tools_seen)
    }

    fn finish(input_tokens: usize, output_tokens: usize) -> crate::provider::ChatEvent {
        crate::provider::ChatEvent::Finish {
            stop_reason: "stop".to_string().into(),
            usage: crate::provider::TokenUsage {
                input_tokens,
                output_tokens,
                ..Default::default()
            },
        }
    }

    enum TimedStep {
        Delay(Duration),
        Item(Result<ChatEvent, ProviderError>),
        Stall,
    }

    #[derive(Default)]
    struct TimedScript {
        setup_delay: Option<Duration>,
        setup_stall: bool,
        steps: Vec<TimedStep>,
    }

    #[derive(Clone)]
    struct TimedProvider {
        id: &'static str,
        calls: Arc<AtomicUsize>,
        models_seen: Arc<Mutex<Vec<String>>>,
        scripts: Arc<Mutex<std::collections::VecDeque<TimedScript>>>,
    }

    impl TimedProvider {
        fn new(scripts: Vec<TimedScript>) -> Self {
            Self::with_id("provider-turn-timed", scripts)
        }

        fn with_id(id: &'static str, scripts: Vec<TimedScript>) -> Self {
            Self {
                id,
                calls: Arc::new(AtomicUsize::new(0)),
                models_seen: Arc::new(Mutex::new(Vec::new())),
                scripts: Arc::new(Mutex::new(scripts.into())),
            }
        }
    }

    #[async_trait::async_trait]
    impl crate::provider::Provider for TimedProvider {
        fn id(&self) -> &str {
            self.id
        }

        fn name(&self) -> &str {
            self.id
        }

        fn clone_box(&self) -> Box<dyn crate::provider::Provider> {
            Box::new(self.clone())
        }

        async fn stream(
            &self,
            request: &ChatRequest,
        ) -> Result<crate::provider::EventStream, ProviderError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.models_seen
                .lock()
                .expect("models_seen mutex")
                .push(request.model.clone());
            let script = self
                .scripts
                .lock()
                .expect("scripts mutex")
                .pop_front()
                .unwrap_or_default();
            if script.setup_stall {
                std::future::pending::<()>().await;
            }
            if let Some(delay) = script.setup_delay {
                tokio::time::sleep(delay).await;
            }
            let steps: std::collections::VecDeque<TimedStep> = script.steps.into();
            let events = stream::unfold(steps, |mut steps| async move {
                loop {
                    match steps.pop_front() {
                        Some(TimedStep::Delay(delay)) => tokio::time::sleep(delay).await,
                        Some(TimedStep::Item(item)) => return Some((item, steps)),
                        Some(TimedStep::Stall) => std::future::pending::<()>().await,
                        None => return None,
                    }
                }
            });
            Ok(Box::pin(events))
        }

        async fn models(&self) -> Result<Vec<crate::provider::ModelInfo>, ProviderError> {
            Ok(Vec::new())
        }
    }

    fn timed_phases(
        setup_ms: u64,
        first_event_ms: u64,
        idle_ms: u64,
        retry_attempts: u8,
    ) -> ProviderTimeoutPhases {
        ProviderTimeoutPhases {
            setup_ms: Some(setup_ms),
            first_event_ms: Some(first_event_ms),
            idle_ms: Some(idle_ms),
            retry_attempts: Some(retry_attempts),
        }
    }

    fn config_with_timeout(provider_id: &str, timeout: ProviderTimeout) -> Config {
        let mut config = Config::default();
        config.provider = Some(
            [(
                provider_id.to_string(),
                ProviderConfig {
                    timeout: Some(timeout),
                    ..ProviderConfig::default()
                },
            )]
            .into_iter()
            .collect(),
        );
        config
    }

    fn text_event(text: &str) -> Result<ChatEvent, ProviderError> {
        Ok(ChatEvent::TextDelta(Arc::new(text.to_string())))
    }

    fn failure_script(error: ProviderError) -> TimedScript {
        TimedScript {
            steps: vec![TimedStep::Item(Err(error))],
            ..TimedScript::default()
        }
    }

    fn success_script(text: &str) -> TimedScript {
        TimedScript {
            steps: vec![
                TimedStep::Item(text_event(text)),
                TimedStep::Item(Ok(finish(1, 1))),
            ],
            ..TimedScript::default()
        }
    }

    fn loop_with_provider(
        provider: Box<dyn crate::provider::Provider>,
    ) -> (crate::agent::r#loop::AgentLoop, tempfile::TempDir) {
        loop_with_config(provider, Config::default())
    }

    fn loop_with_config(
        provider: Box<dyn crate::provider::Provider>,
        config: Config,
    ) -> (crate::agent::r#loop::AgentLoop, tempfile::TempDir) {
        let workspace = tempfile::tempdir().expect("temporary workspace");
        let session_id = format!("provider-turn-{}", uuid::Uuid::new_v4());
        let agent_loop = crate::agent::r#loop::AgentLoop::new(
            Vec::new(),
            provider,
            crate::permission::PermissionChecker::new(None, None),
            crate::tool::ToolRegistry::default(),
            config,
            None,
            None,
            std::sync::Arc::new(crate::context::InMemoryArtifactStore::new()),
            workspace.path().to_path_buf(),
            session_id,
            None,
            None,
        );
        (agent_loop, workspace)
    }

    fn token_request() -> crate::provider::ChatRequest {
        crate::provider::ChatRequest {
            messages: vec![Message::User {
                content: vec![crate::provider::ContentPart::Text {
                    text: "count usage".to_string().into(),
                }],
            }],
            model: "test/model".to_string(),
            tools: None,
            system: None,
            temperature: None,
            top_p: None,
            max_tokens: None,
            response_format: None,
            thinking_budget: None,
            reasoning_effort: None,
            context: Default::default(),
        }
    }

    #[tokio::test]
    async fn a_token_cap_reads_a_counter_that_moves() {
        let (provider, calls, tools_seen) =
            recording_provider(vec![vec![Ok(finish(120, 35))], vec![Ok(finish(12, 8))]]);
        let (mut agent_loop, _workspace) = loop_with_provider(Box::new(provider));
        agent_loop.state.total_tokens = 1_000_000;
        assert_eq!(
            agent_loop.check_limits(),
            None,
            "omitted execution caps leave the run unbounded"
        );
        agent_loop.set_limits(crate::agent::r#loop::ExecutionLimits {
            max_tokens: Some(1_000_000),
            ..Default::default()
        });
        assert_eq!(
            agent_loop.check_limits().as_deref(),
            Some("max tokens (1000000) reached")
        );

        agent_loop.state.total_tokens = 0;
        let mut request = token_request();
        ProviderTurnAdapter::receive_with_retry_context(&mut agent_loop, &mut request, None)
            .await
            .expect("first provider response is received");
        let first_total = agent_loop.state.total_tokens;
        assert!(first_total >= 120 + 35);

        ProviderTurnAdapter::receive_with_retry_context(&mut agent_loop, &mut request, None)
            .await
            .expect("second provider response is received");
        assert!(agent_loop.state.total_tokens > first_total);
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
        assert_eq!(
            tools_seen.lock().expect("tools_seen mutex").as_slice(),
            &[false, false]
        );
    }

    #[test]
    fn backoff_cap_grows_and_saturates_at_thirty_seconds() {
        assert_eq!(backoff_cap(0), Duration::from_secs(1));
        assert_eq!(backoff_cap(1), Duration::from_secs(2));
        assert_eq!(backoff_cap(2), Duration::from_secs(4));
        assert_eq!(backoff_cap(4), Duration::from_secs(16));
        assert_eq!(backoff_cap(5), MAX_RETRY_DELAY);
        assert_eq!(backoff_cap(6), MAX_RETRY_DELAY);
        assert_eq!(backoff_cap(usize::MAX), MAX_RETRY_DELAY);
    }

    #[test]
    fn retry_delay_honors_retry_after_up_to_sixty_seconds() {
        for _ in 0..200 {
            assert!(retry_delay(0, None) <= MAX_RETRY_DELAY);
            assert!(retry_delay(10, None) <= MAX_RETRY_DELAY);
        }
        assert_eq!(
            retry_delay(0, Some(Duration::from_secs(5))),
            Duration::from_secs(5)
        );
        assert_eq!(
            retry_delay(0, Some(Duration::from_secs(3600))),
            Duration::from_secs(60)
        );
        assert_eq!(
            retry_delay(10, Some(Duration::from_secs(45))),
            Duration::from_secs(45)
        );
        let hinted = retry_delay(10, Some(Duration::from_secs(1)));
        assert!(hinted >= Duration::from_secs(1));
        assert!(hinted <= MAX_RETRY_DELAY);
    }

    #[test]
    fn full_jitter_stays_within_bounds() {
        let cap = Duration::from_secs(4);
        for _ in 0..500 {
            let d = apply_full_jitter(cap);
            assert!(d <= cap, "jitter {d:?} exceeded cap {cap:?}");
        }
        assert!(apply_full_jitter(Duration::ZERO).is_zero());
    }

    #[test]
    fn attempt_ids_are_unique_per_attempt() {
        let a = new_attempt_id();
        let b = new_attempt_id();
        assert_eq!(a.len(), 8);
        assert_ne!(a, b);
    }

    #[tokio::test]
    async fn delayed_first_event_is_allowed_within_stream_idle_bound() {
        let bounds = ResolvedProviderTimeout::default();
        assert_eq!(
            stream_idle_timeout(0, &bounds),
            Some(Duration::from_secs(1800))
        );
        assert_eq!(
            stream_idle_timeout(1, &bounds),
            Some(Duration::from_secs(1800))
        );
        let mut events = Box::pin(stream::once(async {
            tokio::time::sleep(Duration::from_millis(30)).await;
            Ok::<_, ProviderError>(ChatEvent::TextDelta(Arc::new("first event".to_string())))
        }));

        let next = next_event_with_idle_timeout(
            events.next(),
            Some(Duration::from_millis(200)),
            &mut None,
        )
        .await;
        assert!(matches!(
            next,
            ProviderStreamWait::Ready(Some(Ok(ChatEvent::TextDelta(text))))
                if text.as_str() == "first event"
        ));
    }

    #[test]
    fn provider_inference_retry_chain_has_no_wall_clock_deadline() {
        let retry = RetryContext::for_provider_inference();
        assert!(retry.remaining_time().is_none());
        assert!(!retry.is_expired());
        assert_eq!(retry.attempts_remaining(), 3);

        let operation = RetryContext::for_operation();
        assert!(operation.remaining_time().is_some());
        assert!(operation.attempts_remaining() > 1);
    }

    #[tokio::test]
    async fn a_silent_provider_stream_still_times_out() {
        let mut events = Box::pin(stream::pending::<Result<ChatEvent, ProviderError>>());
        let wait =
            next_event_with_idle_timeout(events.next(), Some(Duration::from_millis(10)), &mut None)
                .await;

        assert!(matches!(wait, ProviderStreamWait::IdleExpired));
    }

    #[test]
    fn non_provider_errors_are_permanent() {
        let err = AppError::Other(anyhow::anyhow!("boom"));
        assert_eq!(provider_disposition(&err), RetryDisposition::Permanent);
        assert_eq!(provider_error_class(&err), "non_provider");
        assert!(provider_retry_after(&err).is_none());
    }

    #[test]
    fn deferred_schema_retry_requires_typed_pre_response_400_evidence() {
        assert!(is_deferred_schema_rejection(&AppError::Provider(
            ProviderError::api("400", "unsupported field defer_loading")
        )));
        // The discovery-tool requirement is a second, distinct rejection of
        // the same deferral, and the retry answers it identically.
        assert!(is_deferred_schema_rejection(&AppError::Provider(
            ProviderError::api("400", "Deferred tools require tools.tool_search")
        )));
        assert!(is_deferred_schema_rejection(&AppError::Provider(
            ProviderError::api("400", "deferred tools must ship tools.tool_search")
        )));
        for error in [
            AppError::Provider(ProviderError::api("401", "unsupported defer_loading")),
            AppError::Provider(ProviderError::api("400", "invalid tool schema")),
            // A `tool_search` requirement that says nothing about the
            // deferral is not a rejection of the deferral.
            AppError::Provider(ProviderError::api(
                "400",
                "tools.tool_search is required for discovery",
            )),
            AppError::Provider(ProviderError::Transport { kind: "io".into() }),
            AppError::Other(anyhow::anyhow!("HTTP 400 unsupported defer_loading")),
        ] {
            assert!(!is_deferred_schema_rejection(&error));
        }
    }

    #[test]
    fn deferred_schema_downgrade_strips_only_wire_markers() {
        let mut request = ChatRequest {
            messages: vec![],
            model: "same-model".into(),
            tools: Some(vec![
                crate::provider::ToolDefinition {
                    name: "read".into(),
                    description: "read source".into(),
                    parameters: serde_json::json!({"type":"object"}),
                    defer_loading: Some(true),
                },
                crate::provider::ToolDefinition {
                    name: "write".into(),
                    description: "write source".into(),
                    parameters: serde_json::json!({"type":"object"}),
                    defer_loading: Some(false),
                },
            ]),
            system: None,
            temperature: None,
            top_p: None,
            max_tokens: None,
            response_format: None,
            thinking_budget: None,
            reasoning_effort: None,
            context: Default::default(),
        };
        strip_deferred_tool_flags(&mut request);
        assert_eq!(request.model, "same-model");
        let tools = request
            .tools
            .expect("the authorized surface remains present");
        assert_eq!(
            tools
                .iter()
                .map(|tool| tool.name.as_str())
                .collect::<Vec<_>>(),
            ["read", "write"]
        );
        assert!(tools.iter().all(|tool| tool.defer_loading.is_none()));
    }

    async fn ledger_pool() -> sqlx::SqlitePool {
        let name = format!("provider_turn_ledger_{}", uuid::Uuid::new_v4().simple());
        let options = sqlx::sqlite::SqliteConnectOptions::from_str(&format!(
            "file:{name}?mode=memory&cache=shared"
        ))
        .expect("valid sqlite options")
        .create_if_missing(true)
        .busy_timeout(Duration::from_secs(10));
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .expect("connect in-memory sqlite");
        codegg_core::session::schema::migrate(&pool)
            .await
            .expect("migrations run inside the helper");
        pool
    }

    fn ledger_turn(pool: sqlx::SqlitePool, turn_index: i64) -> LedgerTurn {
        LedgerTurn {
            store: crate::session::request_ledger::TurnRequestLedgerStore::new(pool),
            session_id: "session-ledger".to_string(),
            turn_index,
            section_digests: None,
        }
    }

    fn compiled_ledger_prompt() -> crate::agent::prompt::CompiledPrompt {
        let agent = crate::agent::builtins::generated_builtin_agents()
            .into_iter()
            .find(|agent| agent.name == "build")
            .expect("the build agent is a built-in");
        let config = crate::config::schema::Config::default();
        let profile =
            crate::model_profile::ModelProfileResolver::new(&config).resolve("test-model");
        crate::agent::prompt::PromptCompiler::compile(crate::agent::prompt::PromptCompilerInput {
            subject: crate::agent::prompt::PromptSubject::Primary,
            agent: &agent,
            model_profile: &profile,
            config: &config,
            tools: &["read".to_string(), "write".to_string()],
            skills: &[],
            agents: std::slice::from_ref(&agent),
            is_plan_mode: false,
            snapshot: None,
            pin: None,
            execution: None,
            adapter_fingerprint: None,
            runtime_blocks: &[],
        })
    }

    fn loop_with_ledger(pool: sqlx::SqlitePool, workspace: &std::path::Path) -> AgentLoop {
        AgentLoop::new(
            Vec::new(),
            Box::new(crate::research::tests::StubProvider),
            crate::permission::PermissionChecker::new(None, None),
            crate::tool::ToolRegistry::default(),
            crate::config::schema::Config::default(),
            None,
            Some(pool),
            std::sync::Arc::new(crate::context::InMemoryArtifactStore::new()),
            workspace.to_path_buf(),
            "session-ledger".to_string(),
            None,
            None,
        )
    }

    fn ledger_request() -> ChatRequest {
        ChatRequest {
            messages: vec![Message::User {
                content: vec![crate::provider::ContentPart::Text {
                    text: std::sync::Arc::new("inspect the tree".to_string()),
                }],
            }],
            model: "ledger-model".to_string(),
            tools: Some(vec![crate::provider::ToolDefinition {
                name: "read".to_string(),
                description: "read a file".to_string(),
                parameters: serde_json::json!({"type": "object"}),
                defer_loading: None,
            }]),
            system: None,
            temperature: None,
            top_p: None,
            max_tokens: None,
            response_format: None,
            thinking_budget: None,
            reasoning_effort: None,
            context: Default::default(),
        }
    }

    #[test]
    fn the_ledger_effort_label_names_the_selection() {
        let mut request = ledger_request();
        assert_eq!(ledger_effort(&request), None);
        request.reasoning_effort = Some("xhigh".to_string());
        assert_eq!(ledger_effort(&request).as_deref(), Some("xhigh"));
        let mut budgeted = ledger_request();
        budgeted.thinking_budget = Some(4096);
        assert_eq!(
            ledger_effort(&budgeted).as_deref(),
            Some("thinking_budget:4096")
        );
        assert_ne!(ledger_effort(&request), ledger_effort(&budgeted));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn the_stored_tools_digest_is_the_registry_hash() {
        let turn = ledger_turn(ledger_pool().await, 1);
        let request = ledger_request();
        let definitions = request.tools.clone().expect("the request carries tools");
        let expected = crate::context::tool_definitions_hash(&definitions);
        ledger_open_attempt(&turn, &request, 0, "attempt-1")
            .await
            .expect("the attempt is recorded");

        let rows = turn
            .store
            .turn_attempts("session-ledger", 1)
            .await
            .expect("read the turn");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].tools_digest, expected);
        assert_eq!(rows[0].message_count, request.messages.len() as i64);
        assert_eq!(rows[0].model, "ledger-model");
        assert_eq!(rows[0].effort, None);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn settling_records_ok_cancelled_and_failed_outcomes() {
        use crate::session::request_ledger::TurnRequestOutcome;
        let turn = ledger_turn(ledger_pool().await, 1);
        let request = ledger_request();
        let ok_row = ledger_open_attempt(&turn, &request, 0, "attempt-1")
            .await
            .expect("ok attempt recorded");
        let cancelled_row = ledger_open_attempt(&turn, &request, 1, "attempt-2")
            .await
            .expect("cancelled attempt recorded");
        let failed_row = ledger_open_attempt(&turn, &request, 2, "attempt-3")
            .await
            .expect("failed attempt recorded");

        ledger_settle_attempt(&turn, &ok_row, &request, &Ok((Vec::new(), false))).await;
        ledger_settle_attempt(
            &turn,
            &cancelled_row,
            &request,
            &Err((cancelled_error(), false)),
        )
        .await;
        ledger_settle_attempt(
            &turn,
            &failed_row,
            &request,
            &Err((AppError::Other(anyhow::anyhow!("boom")), false)),
        )
        .await;

        let rows = turn
            .store
            .turn_attempts("session-ledger", 1)
            .await
            .expect("read the turn");
        assert_eq!(
            rows.iter().map(|row| row.outcome).collect::<Vec<_>>(),
            vec![
                TurnRequestOutcome::Ok,
                TurnRequestOutcome::Cancelled,
                TurnRequestOutcome::Failed
            ]
        );
        assert_eq!(rows[0].body, None);
        assert_eq!(rows[1].body, None);
        assert!(
            rows[2]
                .body
                .as_deref()
                .is_some_and(|body| body.contains("inspect the tree")),
            "the failed attempt retains the dispatched request"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_ledger_write_failure_leaves_the_request_unrecorded_but_unharmed() {
        let options = sqlx::sqlite::SqliteConnectOptions::from_str(&format!(
            "file:provider_turn_unmigrated_{}?mode=memory&cache=shared",
            uuid::Uuid::new_v4().simple()
        ))
        .expect("valid sqlite options")
        .create_if_missing(true);
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .expect("connect in-memory sqlite");
        let turn = ledger_turn(pool, 1);

        assert_eq!(
            ledger_open_attempt(&turn, &ledger_request(), 0, "attempt-1").await,
            None,
            "an unavailable store yields no row instead of failing the turn"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn recording_an_attempt_leaves_the_dispatched_request_unchanged() {
        let turn = ledger_turn(ledger_pool().await, 1);
        let mut request = ledger_request();
        request.reasoning_effort = Some("high".to_string());
        let before = format!("{request:?}");
        let digests_before = (
            crate::context::tool_hash::system_prompt_digest(&request),
            crate::context::tool_definitions_hash(request.tools.as_deref().unwrap_or(&[])),
            crate::context::tool_hash::message_range_digest(&request.messages),
        );

        ledger_open_attempt(&turn, &request, 0, "attempt-1")
            .await
            .expect("the attempt is recorded");

        assert_eq!(
            format!("{request:?}"),
            before,
            "the ledger only reads the request; what is sent is unchanged"
        );
        assert_eq!(
            (
                crate::context::tool_hash::system_prompt_digest(&request),
                crate::context::tool_definitions_hash(request.tools.as_deref().unwrap_or(&[]),),
                crate::context::tool_hash::message_range_digest(&request.messages),
            ),
            digests_before,
            "the recorded identity is the identity of the dispatched value"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_dispatched_turn_records_the_compiled_prompts_section_digests() {
        let compiled = compiled_ledger_prompt();
        let digests = crate::agent::prompt::section_digests(&compiled.blocks);
        assert!(
            !digests.is_empty(),
            "the compiled prompt has sections to attribute"
        );
        assert!(
            digests.contains_key("harness_contract"),
            "the compiled prompt carries the harness contract section"
        );

        let pool = ledger_pool().await;
        let workspace = tempfile::tempdir().expect("ledger workspace");
        let mut loop_ = loop_with_ledger(pool.clone(), workspace.path());
        loop_.set_prompt_section_digests(digests.clone());
        let mut request = ledger_request();
        request.system = Some(compiled.text);

        let events =
            ProviderTurnAdapter::receive_with_retry_context(&mut loop_, &mut request, None)
                .await
                .expect("the attempt completes");
        assert!(events.is_empty(), "the stub provider streams no events");

        let rows = crate::session::request_ledger::TurnRequestLedgerStore::new(pool)
            .turn_attempts("session-ledger", 1)
            .await
            .expect("read the dispatched turn");
        assert_eq!(rows.len(), 1, "one row for the one attempt");
        assert_eq!(
            rows[0].section_digests.as_ref(),
            Some(&digests),
            "the row carries the compiled prompt's section digests, not a rebuild"
        );
        assert_eq!(
            rows[0].system_digest,
            crate::context::tool_hash::system_prompt_digest(&request),
            "the section map describes the same dispatched system prompt the digest covers"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_sectionless_prompt_records_an_empty_map_rather_than_null() {
        let pool = ledger_pool().await;
        let workspace = tempfile::tempdir().expect("ledger workspace");
        let mut loop_ = loop_with_ledger(pool.clone(), workspace.path());
        loop_.set_prompt_section_digests(std::collections::BTreeMap::new());

        let mut request = ledger_request();
        ProviderTurnAdapter::receive_with_retry_context(&mut loop_, &mut request, None)
            .await
            .expect("the attempt completes");

        let rows = crate::session::request_ledger::TurnRequestLedgerStore::new(pool)
            .turn_attempts("session-ledger", 1)
            .await
            .expect("read the dispatched turn");
        let recorded = rows[0]
            .section_digests
            .as_ref()
            .expect("a prompt with no sections still records a present, empty map");
        assert!(
            recorded.is_empty(),
            "the empty map says 'sections known, none present', not 'unknown'"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_turn_without_a_compiled_prompt_identity_records_no_section_map() {
        let turn = ledger_turn(ledger_pool().await, 1);
        ledger_open_attempt(&turn, &ledger_request(), 0, "attempt-1")
            .await
            .expect("the attempt is recorded");

        let rows = turn
            .store
            .turn_attempts("session-ledger", 1)
            .await
            .expect("read the turn");
        assert_eq!(
            rows[0].section_digests, None,
            "a loop built without a compiled prompt identity records no section map"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn the_ledger_insert_cost_is_bounded() {
        let turn = ledger_turn(ledger_pool().await, 1);
        let request = ledger_request();
        ledger_open_attempt(&turn, &request, 0, "warm-up")
            .await
            .expect("warm-up write");

        let rounds: u32 = 20;
        let started = Instant::now();
        for index in 1..=rounds {
            ledger_open_attempt(&turn, &request, index as usize, "timed")
                .await
                .expect("timed write");
        }
        let per_insert = started.elapsed() / rounds;
        println!("request ledger insert cost: {per_insert:?} per attempt");
        assert!(
            per_insert < Duration::from_millis(50),
            "one indexed insert must not stall dispatch: {per_insert:?}"
        );
    }

    #[test]
    fn resolved_bounds_follow_the_selected_provider_timeout_config() {
        let (provider, _calls, _tools) = recording_provider(vec![]);
        let mut config = Config::default();
        config.provider = Some(
            [
                (
                    "provider-turn-recording".to_string(),
                    ProviderConfig {
                        timeout: Some(ProviderTimeout::Phases(timed_phases(25, 40, 15, 4))),
                        ..ProviderConfig::default()
                    },
                ),
                (
                    "other-provider".to_string(),
                    ProviderConfig {
                        timeout: Some(ProviderTimeout::Disabled(true)),
                        ..ProviderConfig::default()
                    },
                ),
            ]
            .into_iter()
            .collect(),
        );
        let (agent_loop, _workspace) = loop_with_config(Box::new(provider), config);
        let bounds = provider_timeout_bounds(&agent_loop);
        assert_eq!(bounds.setup, Some(Duration::from_millis(25)));
        assert_eq!(bounds.first_event, Some(Duration::from_millis(40)));
        assert_eq!(bounds.idle, Some(Duration::from_millis(15)));
        assert_eq!(bounds.retry_attempts, 4);

        let (default_provider, _calls, _tools) = recording_provider(vec![]);
        let (default_loop, _workspace) = loop_with_provider(Box::new(default_provider));
        let defaults = provider_timeout_bounds(&default_loop);
        assert_eq!(defaults, ResolvedProviderTimeout::default());
        assert_eq!(defaults.setup, Some(Duration::from_secs(1800)));
        assert_eq!(defaults.first_event, Some(Duration::from_secs(1800)));
        assert_eq!(defaults.idle, Some(Duration::from_secs(1800)));
        assert_eq!(defaults.retry_attempts, 3);
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn setup_timeout_uses_the_configured_bound_and_retries_before_output() {
        let provider = TimedProvider::new(vec![
            TimedScript {
                setup_stall: true,
                ..TimedScript::default()
            },
            TimedScript {
                setup_stall: true,
                ..TimedScript::default()
            },
        ]);
        let calls = provider.calls.clone();
        let config = config_with_timeout(
            "provider-turn-timed",
            ProviderTimeout::Phases(timed_phases(10, 1000, 1000, 2)),
        );
        let (mut agent_loop, _workspace) = loop_with_config(Box::new(provider), config);
        let mut request = token_request();
        let started = tokio::time::Instant::now();
        let result =
            ProviderTurnAdapter::receive_with_retry_context(&mut agent_loop, &mut request, None)
                .await;
        let elapsed = started.elapsed();
        assert!(matches!(
            result,
            Err(AppError::Provider(ProviderError::Timeout(ref message)))
                if message == "provider stream timeout"
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert!(elapsed >= Duration::from_millis(20));
        assert!(elapsed < Duration::from_secs(2));
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn first_event_and_inter_event_bounds_reset_on_each_decoded_event() {
        let provider = TimedProvider::new(vec![TimedScript {
            steps: vec![
                TimedStep::Delay(Duration::from_millis(40)),
                TimedStep::Item(text_event("a")),
                TimedStep::Delay(Duration::from_millis(40)),
                TimedStep::Item(text_event("b")),
                TimedStep::Delay(Duration::from_millis(40)),
                TimedStep::Item(Ok(finish(2, 2))),
            ],
            ..TimedScript::default()
        }]);
        let config = config_with_timeout(
            "provider-turn-timed",
            ProviderTimeout::Phases(timed_phases(1000, 50, 50, 1)),
        );
        let (mut agent_loop, _workspace) = loop_with_config(Box::new(provider), config);
        let mut request = token_request();
        let started = tokio::time::Instant::now();
        let events =
            ProviderTurnAdapter::receive_with_retry_context(&mut agent_loop, &mut request, None)
                .await
                .expect("each 40ms gap stays below the 50ms phase bounds");
        assert!(started.elapsed() >= Duration::from_millis(120));
        let text: Vec<&str> = events
            .iter()
            .filter_map(|event| match event {
                ChatEvent::TextDelta(delta) => Some(delta.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(text, vec!["a", "b"]);
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn first_event_uses_first_event_bound_even_when_idle_bound_is_shorter() {
        let provider = TimedProvider::new(vec![TimedScript {
            steps: vec![
                TimedStep::Delay(Duration::from_millis(30)),
                TimedStep::Item(text_event("first")),
                TimedStep::Item(Ok(finish(1, 1))),
            ],
            ..TimedScript::default()
        }]);
        let config = config_with_timeout(
            "provider-turn-timed",
            ProviderTimeout::Phases(timed_phases(1000, 50, 10, 1)),
        );
        let (mut agent_loop, _workspace) = loop_with_config(Box::new(provider), config);
        let mut request = token_request();
        let events =
            ProviderTurnAdapter::receive_with_retry_context(&mut agent_loop, &mut request, None)
                .await
                .expect("the 30ms first-event wait is governed by the 50ms first-event bound");
        assert!(events.iter().any(
            |event| matches!(event, ChatEvent::TextDelta(delta) if delta.as_str() == "first")
        ));
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn silent_stream_after_first_event_times_out_at_the_idle_bound_without_retry() {
        let provider = TimedProvider::new(vec![TimedScript {
            steps: vec![
                TimedStep::Delay(Duration::from_millis(10)),
                TimedStep::Item(text_event("partial")),
                TimedStep::Stall,
            ],
            ..TimedScript::default()
        }]);
        let calls = provider.calls.clone();
        let config = config_with_timeout(
            "provider-turn-timed",
            ProviderTimeout::Phases(timed_phases(1000, 1000, 25, 3)),
        );
        let (mut agent_loop, _workspace) = loop_with_config(Box::new(provider), config);
        let mut request = token_request();
        let started = tokio::time::Instant::now();
        let result =
            ProviderTurnAdapter::receive_with_retry_context(&mut agent_loop, &mut request, None)
                .await;
        let elapsed = started.elapsed();
        let message = match result {
            Err(AppError::Provider(ProviderError::Stream(message))) => message,
            _ => panic!("expected a superseded visible-output interruption"),
        };
        assert!(message.contains("interrupted after visible output"));
        assert!(message.contains("provider stream stalled waiting for next event"));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(elapsed >= Duration::from_millis(35));
        assert!(elapsed < Duration::from_millis(50));
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn silent_stream_before_first_event_times_out_at_the_first_event_bound() {
        let provider = TimedProvider::new(vec![TimedScript {
            steps: vec![TimedStep::Stall],
            ..TimedScript::default()
        }]);
        let calls = provider.calls.clone();
        let config = config_with_timeout(
            "provider-turn-timed",
            ProviderTimeout::Phases(timed_phases(1000, 25, 1000, 1)),
        );
        let (mut agent_loop, _workspace) = loop_with_config(Box::new(provider), config);
        let mut request = token_request();
        let started = tokio::time::Instant::now();
        let result =
            ProviderTurnAdapter::receive_with_retry_context(&mut agent_loop, &mut request, None)
                .await;
        let elapsed = started.elapsed();
        assert!(matches!(
            result,
            Err(AppError::Provider(ProviderError::Timeout(ref message)))
                if message == "provider stream stalled waiting for next event"
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(elapsed >= Duration::from_millis(25));
        assert!(elapsed < Duration::from_millis(40));
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn default_first_event_bound_accepts_a_1500_second_wait() {
        let provider = TimedProvider::new(vec![TimedScript {
            steps: vec![
                TimedStep::Delay(Duration::from_secs(1500)),
                TimedStep::Item(text_event("slow")),
                TimedStep::Item(Ok(finish(1, 1))),
            ],
            ..TimedScript::default()
        }]);
        let (mut agent_loop, _workspace) = loop_with_provider(Box::new(provider));
        let mut request = token_request();
        let started = tokio::time::Instant::now();
        let events =
            ProviderTurnAdapter::receive_with_retry_context(&mut agent_loop, &mut request, None)
                .await
                .expect("1500s first event is within the 1800s default bound");
        let elapsed = started.elapsed();
        assert!(events
            .iter()
            .any(|event| matches!(event, ChatEvent::TextDelta(delta) if delta.as_str() == "slow")));
        assert!(elapsed >= Duration::from_secs(1500));
        assert!(elapsed < Duration::from_secs(1501));
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn stream_activity_resets_the_first_event_bound_without_visible_output() {
        let provider = TimedProvider::new(vec![TimedScript {
            steps: vec![
                TimedStep::Delay(Duration::from_millis(40)),
                TimedStep::Item(Ok(ChatEvent::StreamActivity)),
                TimedStep::Delay(Duration::from_millis(40)),
                TimedStep::Item(Ok(ChatEvent::StreamActivity)),
                TimedStep::Delay(Duration::from_millis(40)),
                TimedStep::Item(text_event("after activity")),
                TimedStep::Item(Ok(finish(1, 1))),
            ],
            ..TimedScript::default()
        }]);
        let calls = provider.calls.clone();
        let config = config_with_timeout(
            "provider-turn-timed",
            ProviderTimeout::Phases(timed_phases(1000, 60, 10, 1)),
        );
        let (mut agent_loop, _workspace) = loop_with_config(Box::new(provider), config);
        let mut request = token_request();
        let started = tokio::time::Instant::now();
        let events =
            ProviderTurnAdapter::receive_with_retry_context(&mut agent_loop, &mut request, None)
                .await
                .expect("each activity arrives within the 60ms first-event bound");
        let elapsed = started.elapsed();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(elapsed >= Duration::from_millis(120));
        assert!(elapsed < Duration::from_millis(200));
        assert!(events.iter().any(
            |event| matches!(event, ChatEvent::TextDelta(delta) if delta.as_str() == "after activity")
        ));
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, ChatEvent::StreamActivity)),
            "activity is liveness, not a delivered event: {events:?}"
        );
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn stream_activity_resets_the_inter_event_bound() {
        let provider = TimedProvider::new(vec![TimedScript {
            steps: vec![
                TimedStep::Delay(Duration::from_millis(10)),
                TimedStep::Item(text_event("start")),
                TimedStep::Delay(Duration::from_millis(30)),
                TimedStep::Item(Ok(ChatEvent::StreamActivity)),
                TimedStep::Delay(Duration::from_millis(30)),
                TimedStep::Item(text_event("more")),
                TimedStep::Item(Ok(finish(2, 2))),
            ],
            ..TimedScript::default()
        }]);
        let calls = provider.calls.clone();
        let config = config_with_timeout(
            "provider-turn-timed",
            ProviderTimeout::Phases(timed_phases(1000, 1000, 50, 1)),
        );
        let (mut agent_loop, _workspace) = loop_with_config(Box::new(provider), config);
        let mut request = token_request();
        let started = tokio::time::Instant::now();
        let events =
            ProviderTurnAdapter::receive_with_retry_context(&mut agent_loop, &mut request, None)
                .await
                .expect("each 30ms gap stays below the 50ms idle bound");
        let elapsed = started.elapsed();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(elapsed >= Duration::from_millis(70));
        assert!(elapsed < Duration::from_millis(150));
        let text: Vec<&str> = events
            .iter()
            .filter_map(|event| match event {
                ChatEvent::TextDelta(delta) => Some(delta.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(text, vec!["start", "more"]);
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn disabled_timeout_has_no_inactivity_bound_and_cancels_during_setup() {
        let provider = TimedProvider::new(vec![TimedScript {
            setup_stall: true,
            ..TimedScript::default()
        }]);
        let calls = provider.calls.clone();
        let config = config_with_timeout("provider-turn-timed", ProviderTimeout::Disabled(true));
        let (mut agent_loop, _workspace) = loop_with_config(Box::new(provider), config);
        let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
        agent_loop.set_cancel_receiver(cancel_rx);
        let mut request = token_request();
        let started = tokio::time::Instant::now();
        let cancel = async {
            tokio::time::sleep(Duration::from_millis(5)).await;
            cancel_tx.send(true).expect("cancel receiver stays alive");
        };
        let (result, ()) = tokio::join!(
            ProviderTurnAdapter::receive_with_retry_context(&mut agent_loop, &mut request, None),
            cancel
        );
        assert!(matches!(result, Err(AppError::Cancelled)));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(started.elapsed() >= Duration::from_millis(5));
        assert!(started.elapsed() < Duration::from_millis(20));
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn cancellation_during_first_event_wait_is_prompt() {
        let provider = TimedProvider::new(vec![TimedScript {
            steps: vec![TimedStep::Stall],
            ..TimedScript::default()
        }]);
        let calls = provider.calls.clone();
        let (mut agent_loop, _workspace) = loop_with_provider(Box::new(provider));
        let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
        agent_loop.set_cancel_receiver(cancel_rx);
        let mut request = token_request();
        let started = tokio::time::Instant::now();
        let cancel = async {
            tokio::time::sleep(Duration::from_millis(5)).await;
            cancel_tx.send(true).expect("cancel receiver stays alive");
        };
        let (result, ()) = tokio::join!(
            ProviderTurnAdapter::receive_with_retry_context(&mut agent_loop, &mut request, None),
            cancel
        );
        assert!(matches!(result, Err(AppError::Cancelled)));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(started.elapsed() >= Duration::from_millis(5));
        assert!(started.elapsed() < Duration::from_millis(20));
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn cancellation_during_active_streaming_is_prompt() {
        let provider = TimedProvider::new(vec![TimedScript {
            steps: vec![
                TimedStep::Delay(Duration::from_millis(1)),
                TimedStep::Item(text_event("partial")),
                TimedStep::Stall,
            ],
            ..TimedScript::default()
        }]);
        let calls = provider.calls.clone();
        let (mut agent_loop, _workspace) = loop_with_provider(Box::new(provider));
        let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
        agent_loop.set_cancel_receiver(cancel_rx);
        let mut request = token_request();
        let started = tokio::time::Instant::now();
        let cancel = async {
            tokio::time::sleep(Duration::from_millis(10)).await;
            cancel_tx.send(true).expect("cancel receiver stays alive");
        };
        let (result, ()) = tokio::join!(
            ProviderTurnAdapter::receive_with_retry_context(&mut agent_loop, &mut request, None),
            cancel
        );
        assert!(matches!(result, Err(AppError::Cancelled)));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(started.elapsed() >= Duration::from_millis(10));
        assert!(started.elapsed() < Duration::from_millis(30));
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn cancellation_during_retry_backoff_prevents_another_attempt() {
        let provider = TimedProvider::new(vec![
            failure_script(ProviderError::rate_limited(Some(Duration::from_secs(60)))),
            success_script("should not be requested"),
        ]);
        let calls = provider.calls.clone();
        let (mut agent_loop, _workspace) = loop_with_provider(Box::new(provider));
        let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
        agent_loop.set_cancel_receiver(cancel_rx);
        let mut request = token_request();
        let started = tokio::time::Instant::now();
        let cancel = async {
            tokio::time::sleep(Duration::from_millis(5)).await;
            cancel_tx.send(true).expect("cancel receiver stays alive");
        };
        let (result, ()) = tokio::join!(
            ProviderTurnAdapter::receive_with_retry_context(&mut agent_loop, &mut request, None),
            cancel
        );
        assert!(matches!(result, Err(AppError::Cancelled)));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(started.elapsed() >= Duration::from_millis(5));
        assert!(started.elapsed() < Duration::from_millis(20));
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn retry_after_hint_is_honored_for_pre_output_rate_limits() {
        let provider = TimedProvider::new(vec![
            failure_script(ProviderError::rate_limited(Some(Duration::from_secs(45)))),
            success_script("recovered"),
        ]);
        let calls = provider.calls.clone();
        let (mut agent_loop, _workspace) = loop_with_provider(Box::new(provider));
        let mut request = token_request();
        let started = tokio::time::Instant::now();
        let events =
            ProviderTurnAdapter::receive_with_retry_context(&mut agent_loop, &mut request, None)
                .await
                .expect("same provider retry after the hinted wait succeeds");
        let elapsed = started.elapsed();
        assert!(events.iter().any(
            |event| matches!(event, ChatEvent::TextDelta(delta) if delta.as_str() == "recovered")
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert!(elapsed >= Duration::from_secs(45));
        assert!(elapsed < Duration::from_secs(46));
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn retry_after_hint_above_sixty_seconds_is_capped() {
        let provider = TimedProvider::new(vec![
            failure_script(ProviderError::RateLimited {
                retry_after: Some(Duration::from_secs(3600)),
            }),
            success_script("capped"),
        ]);
        let (mut agent_loop, _workspace) = loop_with_provider(Box::new(provider));
        let mut request = token_request();
        let started = tokio::time::Instant::now();
        ProviderTurnAdapter::receive_with_retry_context(&mut agent_loop, &mut request, None)
            .await
            .expect("the capped wait still retries and succeeds");
        let elapsed = started.elapsed();
        assert!(elapsed >= Duration::from_secs(60));
        assert!(elapsed < Duration::from_secs(61));
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn pre_output_transient_retry_keeps_selected_provider_and_model() {
        let provider = TimedProvider::with_id(
            "provider-turn-timed",
            vec![
                failure_script(ProviderError::Timeout("transient setup".into())),
                success_script("after retry"),
            ],
        );
        let calls = provider.calls.clone();
        let models_seen = provider.models_seen.clone();
        let config = config_with_timeout(
            "provider-turn-timed",
            ProviderTimeout::Phases(timed_phases(1000, 1000, 1000, 2)),
        );
        let (mut agent_loop, _workspace) = loop_with_config(Box::new(provider), config);
        let mut request = token_request();
        request.model = "selected/model-a".to_string();
        let events =
            ProviderTurnAdapter::receive_with_retry_context(&mut agent_loop, &mut request, None)
                .await
                .expect("second attempt succeeds on the same provider");
        assert!(events.iter().any(
            |event| matches!(event, ChatEvent::TextDelta(delta) if delta.as_str() == "after retry")
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(
            models_seen.lock().expect("models_seen mutex").as_slice(),
            &[
                "selected/model-a".to_string(),
                "selected/model-a".to_string()
            ]
        );
        assert_eq!(agent_loop.services.provider.id(), "provider-turn-timed");
        assert_eq!(agent_loop.services.provider.name(), "provider-turn-timed");
        assert_eq!(request.model, "selected/model-a");
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn retry_attempts_bound_provider_calls() {
        let provider = TimedProvider::new(vec![
            failure_script(ProviderError::Timeout("first".into())),
            failure_script(ProviderError::Timeout("second".into())),
            success_script("never reached"),
        ]);
        let calls = provider.calls.clone();
        let config = config_with_timeout(
            "provider-turn-timed",
            ProviderTimeout::Phases(timed_phases(1000, 1000, 1000, 2)),
        );
        let (mut agent_loop, _workspace) = loop_with_config(Box::new(provider), config);
        let mut request = token_request();
        let result =
            ProviderTurnAdapter::receive_with_retry_context(&mut agent_loop, &mut request, None)
                .await;
        assert!(matches!(
            result,
            Err(AppError::Provider(ProviderError::Timeout(ref message))) if message == "second"
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn expired_passed_chain_does_not_stop_provider_retry() {
        let provider = TimedProvider::new(vec![
            failure_script(ProviderError::Timeout("first".into())),
            failure_script(ProviderError::Timeout("second".into())),
            success_script("third attempt succeeds"),
        ]);
        let calls = provider.calls.clone();
        let (mut agent_loop, _workspace) = loop_with_provider(Box::new(provider));
        let mut request = token_request();
        let chain = RetryContext::new(3, Duration::from_millis(1));
        std::thread::sleep(Duration::from_millis(5));
        assert!(
            chain.is_expired(),
            "the caller chain carries an expired deadline"
        );
        let events = ProviderTurnAdapter::receive_with_retry_context(
            &mut agent_loop,
            &mut request,
            Some(chain),
        )
        .await
        .expect("provider inference ignores the passed wall-clock deadline");
        assert!(events
            .iter()
            .any(|event| matches!(event, ChatEvent::TextDelta(delta) if delta.as_str() == "third attempt succeeds")));
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn caller_chain_attempts_still_narrow_provider_retries() {
        let provider = TimedProvider::new(vec![
            failure_script(ProviderError::Timeout("first".into())),
            success_script("must not be reached"),
        ]);
        let calls = provider.calls.clone();
        let (mut agent_loop, _workspace) = loop_with_provider(Box::new(provider));
        let mut request = token_request();
        let chain = RetryContext::without_deadline(1);
        let result = ProviderTurnAdapter::receive_with_retry_context(
            &mut agent_loop,
            &mut request,
            Some(chain),
        )
        .await;
        assert!(matches!(
            result,
            Err(AppError::Provider(ProviderError::Timeout(ref message))) if message == "first"
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn pre_output_stream_error_is_retried_within_attempt_bound() {
        let provider = TimedProvider::new(vec![
            failure_script(ProviderError::Stream(
                "provider stream reported an error".into(),
            )),
            success_script("recovered after stream error"),
        ]);
        let calls = provider.calls.clone();
        let config = config_with_timeout(
            "provider-turn-timed",
            ProviderTimeout::Phases(timed_phases(1000, 1000, 1000, 2)),
        );
        let (mut agent_loop, _workspace) = loop_with_config(Box::new(provider), config);
        let mut request = token_request();
        let events =
            ProviderTurnAdapter::receive_with_retry_context(&mut agent_loop, &mut request, None)
                .await
                .expect("pre-output stream error is retried on the same provider");
        assert!(events.iter().any(
            |event| matches!(event, ChatEvent::TextDelta(delta) if delta.as_str() == "recovered after stream error")
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn visible_output_failure_is_not_retried() {
        let provider = TimedProvider::new(vec![
            TimedScript {
                steps: vec![
                    TimedStep::Item(text_event("partial")),
                    TimedStep::Item(Err(ProviderError::Stream("connection reset".into()))),
                ],
                ..TimedScript::default()
            },
            success_script("must not be requested"),
        ]);
        let calls = provider.calls.clone();
        let (mut agent_loop, _workspace) = loop_with_provider(Box::new(provider));
        let mut request = token_request();
        let result =
            ProviderTurnAdapter::receive_with_retry_context(&mut agent_loop, &mut request, None)
                .await;
        let message = match result {
            Err(AppError::Provider(ProviderError::Stream(message))) => message,
            _ => panic!("expected a superseded visible-output error"),
        };
        assert!(message.contains("interrupted after visible output"));
        assert!(message.contains("connection reset"));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn terminal_provider_error_text_does_not_expose_url_credentials() {
        let secret = "sk-provider-turn-secret-value";
        let provider = TimedProvider::new(vec![failure_script(ProviderError::api_with_url(
            "500",
            "upstream failed",
            format!("https://api.example.test/v1?key={secret}"),
        ))]);
        let config = config_with_timeout(
            "provider-turn-timed",
            ProviderTimeout::Phases(timed_phases(1000, 1000, 1000, 1)),
        );
        let (mut agent_loop, _workspace) = loop_with_config(Box::new(provider), config);
        let mut request = token_request();
        let result =
            ProviderTurnAdapter::receive_with_retry_context(&mut agent_loop, &mut request, None)
                .await;
        let error = match result {
            Err(error) => error,
            Ok(_) => panic!("the 500 is terminal at one configured attempt"),
        };
        assert!(!error.to_string().contains(secret));
        assert!(!provider_error_class(&error).contains(secret));

        let transport: AppError = AppError::Provider(
            eggfetch_core::Error::InvalidUrl(format!("https://api.example.test/v1?key={secret}"))
                .into(),
        );
        assert!(!transport.to_string().contains(secret));
        assert!(!format!("{transport:?}").contains(secret));
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn concurrent_slow_turns_complete_with_independent_timers() {
        let script = || TimedScript {
            steps: vec![
                TimedStep::Delay(Duration::from_millis(30)),
                TimedStep::Item(text_event("a")),
                TimedStep::Delay(Duration::from_millis(20)),
                TimedStep::Item(Ok(finish(1, 1))),
            ],
            ..TimedScript::default()
        };
        let provider_a = TimedProvider::new(vec![script()]);
        let provider_b = TimedProvider::new(vec![script()]);
        let config = config_with_timeout(
            "provider-turn-timed",
            ProviderTimeout::Phases(timed_phases(500, 40, 25, 1)),
        );
        let (mut loop_a, _ws_a) = loop_with_config(Box::new(provider_a), config.clone());
        let (mut loop_b, _ws_b) = loop_with_config(Box::new(provider_b), config);
        let mut request_a = token_request();
        let mut request_b = token_request();
        let started = tokio::time::Instant::now();
        let (result_a, result_b) = tokio::join!(
            ProviderTurnAdapter::receive_with_retry_context(&mut loop_a, &mut request_a, None),
            ProviderTurnAdapter::receive_with_retry_context(&mut loop_b, &mut request_b, None),
        );
        assert!(result_a.is_ok());
        assert!(result_b.is_ok());
        let elapsed = started.elapsed();
        assert!(elapsed >= Duration::from_millis(50));
        assert!(elapsed < Duration::from_millis(80));
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn cancelling_one_concurrent_turn_leaves_the_other_complete() {
        let script = || TimedScript {
            steps: vec![
                TimedStep::Delay(Duration::from_millis(30)),
                TimedStep::Item(text_event("a")),
                TimedStep::Delay(Duration::from_millis(20)),
                TimedStep::Item(Ok(finish(1, 1))),
            ],
            ..TimedScript::default()
        };
        let provider_a = TimedProvider::new(vec![script()]);
        let provider_b = TimedProvider::new(vec![script()]);
        let calls_a = provider_a.calls.clone();
        let calls_b = provider_b.calls.clone();
        let config = config_with_timeout(
            "provider-turn-timed",
            ProviderTimeout::Phases(timed_phases(500, 50, 40, 1)),
        );
        let (mut loop_a, _ws_a) = loop_with_config(Box::new(provider_a), config.clone());
        let (mut loop_b, _ws_b) = loop_with_config(Box::new(provider_b), config);
        let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
        loop_a.set_cancel_receiver(cancel_rx);
        let (_keep_b_tx, cancel_rx_b) = tokio::sync::watch::channel(false);
        loop_b.set_cancel_receiver(cancel_rx_b);
        let mut request_a = token_request();
        let mut request_b = token_request();
        let cancel_a = async {
            tokio::time::sleep(Duration::from_millis(10)).await;
            cancel_tx.send(true).expect("cancel receiver stays alive");
        };
        let (result_a, result_b, ()) = tokio::join!(
            ProviderTurnAdapter::receive_with_retry_context(&mut loop_a, &mut request_a, None),
            ProviderTurnAdapter::receive_with_retry_context(&mut loop_b, &mut request_b, None),
            cancel_a
        );
        assert!(matches!(result_a, Err(AppError::Cancelled)));
        let events_b = result_b.expect("the uncancelled turn completes with independent timers");
        assert!(events_b
            .iter()
            .any(|event| matches!(event, ChatEvent::TextDelta(delta) if delta.as_str() == "a")));
        assert_eq!(calls_a.load(Ordering::SeqCst), 1);
        assert_eq!(calls_b.load(Ordering::SeqCst), 1);
    }
}
