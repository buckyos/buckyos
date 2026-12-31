# AICC Usage Log DB Technical Requirements

## 1. Goal

`aicc-usage-log-db` provides a durable local usage log for AICC completed provider calls.

The goal is to support basic local usage statistics, such as:

- usage by provider in the last 1 day
- usage by provider in the last 7 days
- usage by model or capability in a time range

This database is not a financial ledger. Provider or server financial data may be recorded as a snapshot, but authoritative billing and reconciliation remain on the server side.

## 2. Non-Goals

- Do not implement payment, balance, invoice, or authoritative billing logic.
- Do not depend on TaskMgr completed tasks as the source of truth.
- Do not require a complex aggregation engine in the first version.
- Do not block provider execution because optional financial snapshot data is missing.

## 3. Data Classification

### Durable Data

`aicc_usage_event`

Append-only records for successful AICC provider completions. This data must survive service restart, completed task cleanup, overlay install, and upgrade.

### Disposable Data

In-memory route metrics, temporary task events, and TaskMgr completed task records are not usage log source data.

## 4. Storage Strategy

AICC must use the platform RDB instance for usage log structured data.

The first version only needs one table. Future summary tables can be added later if query performance requires them.

## 5. Event Write Rule

AICC must write one usage event after a provider call completes successfully.

The same write path must be used for:

- `ProviderStartResult::Immediate`
- long task final event

Successful final summary must include `usage`. If usage is missing, AICC should treat it as a provider protocol error rather than writing a successful usage event.

Optional financial data can be recorded if present. Missing financial data must not make a successful usage event invalid.

## 6. Minimal Schema

Table: `aicc_usage_event`

| Column | Type | Nullable | Description |
|---|---|---:|---|
| `event_id` | TEXT PK | NO | Stable usage event id. |
| `tenant_id` | TEXT | NO | User / tenant identity from RPC context. |
| `user_id` | TEXT | NO | Authenticated user identity from RPC context. |
| `caller_app_id` | TEXT | YES | Caller app id if available. |
| `task_id` | TEXT | NO | AICC external task id. |
| `trace_id` | TEXT | YES | Canonical AICC trace id shared with routing, task data, progress events, and route trace. |
| `idempotency_key` | TEXT | YES | Request idempotency key if provided. |
| `method` | TEXT | NO | Canonical typed/helper method. |
| `capability` | TEXT | NO | AICC capability, such as `LlmRouter` or `Text2Image`. |
| `request_model` | TEXT | NO | Logical model requested by caller, such as `llm.plan.default`. |
| `provider_instance_name` | TEXT | NO | Selected Provider Instance identity. |
| `provider_model` | TEXT | NO | Resolved provider model. This field should contain enough information to identify provider, instance, and real model. |
| `input_tokens` | INTEGER | YES | Input token count when available. |
| `output_tokens` | INTEGER | YES | Output token count when available. |
| `total_tokens` | INTEGER | YES | Total token count when available. |
| `request_units` | INTEGER | YES | Generic request/unit count for non-token providers. |
| `usage_json` | TEXT | NO | Serialized normalized usage object for full detail and future extension. |
| `finance_snapshot_json` | TEXT | YES | Optional provider/server reported finance snapshot. Non-authoritative. |
| `created_at_ms` | INTEGER | NO | Event creation time in Unix milliseconds. |
| `fallback_from` | TEXT | YES | Set when the usecase's "when unavailable" policy replaced the selected model: the exact model that failed. `provider_model` is the model that actually ran ([aicc_router.md §9.3](aicc_router.md#93-不可用时策略on_unavailable)). |
| `origin_zone` | TEXT | YES | Set only on events imported by `credit.import` from another Zone's AICC: that Zone's DID. Events written here leave it empty ([aicc_user_policy.md §5.1](aicc_user_policy.md)). |
| metered dimensions | BIGINT / DOUBLE PRECISION | YES | One column per other metered field of `usage_json`, named as the `AiUsage` field: `cache_read_input_tokens`, `cache_write_input_tokens`, `cache_write_1h_input_tokens`, `reasoning_tokens`, `audio_input_tokens`, `audio_output_tokens`, `image_input_tokens`, `image_output_tokens`, `video_input_tokens`, `video_output_tokens`, `image_units`, `reference_images`, `characters` (BIGINT); `audio_seconds`, `video_seconds`, `compute_seconds`, `megapixels` (DOUBLE PRECISION). Filled from `usage_json` on write (schema 7); events written before keep them only in `usage_json`. The column list is `usage_dimensions` in `frame/aicc/src/storage/mod.rs`. |

Indexes:

- `idx_aicc_usage_event_time` on `created_at_ms`
- `idx_aicc_usage_event_tenant_time` on `(tenant_id, created_at_ms)`
- `idx_aicc_usage_event_trace_time` on `(trace_id, created_at_ms)`
- `idx_aicc_usage_event_user_time` on `(user_id, created_at_ms)`
- `idx_aicc_usage_event_method_time` on `(method, created_at_ms)`
- `idx_aicc_usage_event_provider_instance_time` on `(provider_instance_name, created_at_ms)`
- `idx_aicc_usage_event_model_time` on `(provider_model, created_at_ms)`
- `idx_aicc_usage_event_request_model_time` on `(request_model, created_at_ms)`

Constraints:

- `event_id` must be unique.
- If `idempotency_key` is present, `(tenant_id, idempotency_key)` should be unique for successful usage events.
- `(tenant_id, task_id)` should be unique.

## 7. Query Requirements

The usage log query API should be flexible enough for both dashboards and debugging.

The first version should provide one general query interface instead of many fixed report APIs:

`query_usage`

Input:

- `time_range`
  - explicit: `start_time_ms` and `end_time_ms`
  - shortcut: `last_1d`, `last_7d`, `last_30d`
- optional filters
  - `tenant_ids`
  - `caller_app_ids`
  - `caller_app_query`
  - `request_models`
  - `provider_models`
  - `provider_model_query`
  - `provider_instance_names`
  - `provider_instance_query`
  - `capabilities`
  - `task_ids`
  - `idempotency_keys`
  - `fallback_only`: only events with `fallback_from`
  - `local_only`: when true, select only events recorded by this Zone (`origin_zone IS NULL`) before aggregation, counting and pagination. Omitted or false includes imported history.

Array filter fields use exact multi-value matching. Empty arrays mean no filter on that dimension. `*_query` fields use case-insensitive fuzzy matching for UI text filters, such as selecting all provider models whose name contains `gpt5`.
- optional grouping
  - no group: return a total summary
  - one or more dimensions: `provider_model`, `request_model`, `capability`, `caller_app_id`, `tenant_id`
- optional time bucket
  - `hour`
  - `day`
  - no bucket
- optional output mode
  - `summary`: `total`, plus grouped / bucketed rows when asked
  - `events`: `total` and one page of raw usage events
  - `summary_and_events`: both, for debugging
  - `page`: only one page of raw events and `total_count` (the number of matching events); no aggregate, no `group_by` or `time_bucket`
  - `groups`: only one page of grouped rows; requires `group_by`, no `time_bucket`
  - `page` and `groups` let a dashboard load its list, totals and breakdowns as separate requests, so paging one does not recompute the others
- pagination for raw events
  - `limit` (default 100, maximum 1000)
  - `cursor`
  - `sort_order`: `desc` (default, newest first) or `asc` (oldest first). Events are ordered by `created_at_ms`, and events with the same time by `event_id`, both in the same direction, so a page boundary inside equal timestamps neither repeats nor skips an event. A cursor belongs to the order it was issued in: passing it with the other order is `InvalidCursor`. `total_count` does not depend on the order.
- pagination for grouped rows (every mode that returns them)
  - `group_limit` (default and maximum 1000) and `group_offset`
  - groups are ordered by total tokens, then requests (both descending), then their values; `next_group_offset` is set while more groups remain
  - `caller_app_id` groups calls without an App, with an empty one or from `system` as `system`, as the filter does

Output:

- `total_requests`
- aggregated usage values
- `finance_totals`: valid finance snapshots grouped by normalized currency and sorted by currency
- `finance_complete`: false when any event lacks a valid finance snapshot or a currency subtotal overflows; valid subtotals remain available
- `credit_total` / `credit_complete`: AI Credit charged; incomplete when a charge is `unpriced` or `unknown_usage`
- `dimensions`: sums of the metered dimension columns by `AiUsage` field name, over the events that reported each; a field no event reported is absent
- grouped rows when grouping is set
- bucketed rows when a time bucket is set
- raw events when requested, with `total_count` and `execution_states`
- `next_cursor` when more raw events are available
- `next_group_offset` when more groups are available
- `total` is absent in the `page` and `groups` modes
- zero events return an empty `finance_totals` with `finance_complete=true`

To sum usage across Zones after a user moves, query each original Zone once for the same time range with `filters.local_only` set to `true` on every page. Upgrade all participating AICCs first. Older versions reject unknown filters. Missing an original Zone omits its usage.

Paging all events of a range in time order (`output_mode: "page"` with `sort_order: "asc"`), for example to export or reconcile them:

```json
{ "time_range": { "kind": "explicit", "start_time_ms": 1764547200000, "end_time_ms": 1764633600000 },
  "output_mode": "page", "sort_order": "asc", "limit": 500 }
```

The response carries the oldest 500 events, `total_count` and, while more remain, `next_cursor`. The next page repeats the same request with that cursor:

```json
{ "time_range": { "kind": "explicit", "start_time_ms": 1764547200000, "end_time_ms": 1764633600000 },
  "output_mode": "page", "sort_order": "asc", "limit": 500, "cursor": "<next_cursor of the previous page>" }
```

Paging stops when a response has no `next_cursor`. The filters and the time range must stay the same across pages; the explicit range is half-open, `[start_time_ms, end_time_ms)`, so a relative range (`last_1d`) moves between pages and suits a list a person scrolls, not an export. Without `sort_order` the same requests page newest first.

Required common queries:

- total usage for the last 1 day
- total usage for the last 7 days
- usage by provider model for the last 1 day
- usage by provider model for the last 7 days
- usage by request model and provider model in a custom time range
- recent raw events for a provider model or task

The first version can aggregate in service code after selecting rows from RDB. SQL aggregation can be added later. The API shape should not assume only provider-based summaries.

## 8. Usage Semantics

`usage_json` is the local usage fact recorded by AICC.

For LLM calls it should include token usage when available:

- `input_tokens`
- `output_tokens`
- `total_tokens`

The token fields must also be copied to top-level columns so SQL can aggregate common statistics without parsing JSON.

For non-token providers, `usage_json` represents usage with `request_units`,
`image_units`, `reference_images`, `characters`, `audio_seconds`, `video_seconds`,
`compute_seconds`, and `megapixels`. Token usage additionally records cache-read,
cache-write, reasoning, and per-modality (audio / image / video, input and output) token
counts. The full field set is `buckyos_api::AiUsage`. A Provider-reported cost is the
number `reported_cost`, in the currency the Provider Rules' `reported_cost` declaration
names; `cost` is the Provider cost AICC settled the call at. The dedicated SQL projection keeps the stable aggregate
columns and one column per metered dimension (§6); `usage_json` keeps the full
object.

## 9. Finance Snapshot Semantics

`finance_snapshot_json` is optional and non-authoritative.

It can store provider/server reported values such as:

- `amount`
- `currency`
- `credits_used`
- `source`
- `provider_trace_id`

AICC must not use this field as the final billing ledger. Server-side billing remains the reconciliation authority.

## 10. Retention

Usage events must not follow TaskMgr completed task cleanup.

Initial retention can be simple:

- keep usage events indefinitely, or
- keep at least 90 days if a cleanup policy is required.

The exact cleanup policy should be configurable later.

## 11. Acceptance Criteria

- A completed AICC request with usage writes exactly one durable usage event.
- Repeating the same `tenant_id + idempotency_key` does not create duplicate usage events.
- Completed TaskMgr task deletion does not remove usage events.
- A query for `last_1d` can return usage grouped by provider.
- A query for `last_7d` can return usage grouped by provider.
- Provider financial snapshot is stored when present but is not required for success.
- Missing usage in a successful provider final result is treated as provider protocol error.
