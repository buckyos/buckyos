// The items the configuration subscription tests publish. Every item is a
// whole copy of a repository file (or a new file built from one), so the
// published content stays valid for the AICC built from the same tree.
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { AICC_METADATA_DIR, type FeedSourceFile } from "./config_feed_fixture_service.ts";

/**
 * A repository document. Catalog documents no longer carry `revision_seq` (AICC
 * rejects it; the item `iat` replaced it), so a copy never brings it along.
 */
async function json(path: string): Promise<Record<string, unknown>> {
  const document = JSON.parse(await readFile(join(AICC_METADATA_DIR, path), "utf8")) as Record<string, unknown>;
  delete document.revision_seq;
  return document;
}

function objects(value: unknown, field: string): Array<Record<string, unknown>> {
  if (!Array.isArray(value)) throw new Error(`${field} must be an array`);
  return value.map((item) => {
    if (!item || typeof item !== "object" || Array.isArray(item)) {
      throw new Error(`${field} entry must be an object`);
    }
    return item as Record<string, unknown>;
  });
}

/** A new document shaped like `base`: keeps its header fields (format, schema, …). */
function headerOf(base: Record<string, unknown>, fields: string[]): Record<string, unknown> {
  return Object.fromEntries(fields.filter((field) => field in base).map((field) => [field, base[field]]));
}

const HEADER_FIELDS = ["format", "schema_version", "schema_revision"];

export const FEED_TEST_PROFILE_ID = "aicc-config-feed-openai";
export const FEED_TEST_RULES_ID = "aicc-config-feed-openai";
export const FEED_TEST_MOUNT_V1 = "embedding.text.aicc-config-feed.v1";
export const FEED_TEST_MOUNT_V2 = "embedding.text.aicc-config-feed.v2";
export type FeedPhase = "v1" | "v2";

export function feedTestDisplayName(phase: FeedPhase): string {
  return `AICC Config Feed ${phase.toUpperCase()}`;
}

/** The OpenAI Model Driver with a test mount on text-embedding-3-large; v1 also drops text-embedding-3-small
 * together with its relative price (a Model Driver only prices models it has). */
async function openAiModelDriver(phase: FeedPhase): Promise<Record<string, unknown>> {
  const catalog = await json("models/openai.model.json");
  const models = objects(catalog.models, "openai.models");
  const embedding = models.find((model) => model.id === "text-embedding-3-large");
  if (!embedding || !Array.isArray(embedding.logical_mounts)) {
    throw new Error("the OpenAI Model Driver has no text-embedding-3-large logical mounts");
  }
  embedding.logical_mounts = [
    ...embedding.logical_mounts.filter((mount) => mount !== FEED_TEST_MOUNT_V1 && mount !== FEED_TEST_MOUNT_V2),
    phase === "v1" ? FEED_TEST_MOUNT_V1 : FEED_TEST_MOUNT_V2,
  ];
  if (phase === "v1") {
    catalog.models = models.filter((model) => model.id !== "text-embedding-3-small");
    if (Array.isArray(catalog.relative_pricing)) {
      catalog.relative_pricing = objects(catalog.relative_pricing, "openai.relative_pricing")
        .filter((price) => price.id !== "text-embedding-3-small");
    }
  } else {
    catalog.models = models;
  }
  return catalog;
}

/** Provider Rules for a profile that only exists in the feed. */
async function dynamicProviderRules(): Promise<Record<string, unknown>> {
  const openAi = await json("providers/openai.provider.json");
  return {
    ...headerOf(openAi, HEADER_FIELDS),
    provider_profile_id: FEED_TEST_RULES_ID,
    models: [],
    patterns: objects(openAi.patterns, "openai.provider.patterns"),
    variants: objects(openAi.variants, "openai.provider.variants"),
  };
}

/** SN maps text-embedding-3-small; v1 removes that mapping together with the model. */
async function snProviderRules(phase: FeedPhase): Promise<Record<string, unknown>> {
  const rules = await json("providers/sn.provider.json");
  if (phase === "v1") {
    const overrides = rules.model_driver_overrides;
    if (!overrides || typeof overrides !== "object" || Array.isArray(overrides)) {
      throw new Error("the SN Provider Rules have no model_driver_overrides");
    }
    delete (overrides as Record<string, unknown>)["text-embedding-3-small"];
    rules.models = objects(rules.models, "sn.provider.models").filter((model) => model.id !== "text-embedding-3-small");
  }
  return rules;
}

/** A Known Provider that only exists in the feed, cloned from OpenAI. */
async function dynamicKnownProvider(phase: FeedPhase): Promise<Record<string, unknown>> {
  const openAi = await json("known-providers/openai.known-provider.json");
  const provider = structuredClone(objects(openAi.providers, "openai.known.providers")[0]);
  provider.provider_profile_id = FEED_TEST_PROFILE_ID;
  provider.provider_rules_id = FEED_TEST_RULES_ID;
  provider.discovery_behavior_id = "standard-models";
  provider.display_name = feedTestDisplayName(phase);
  return {
    ...headerOf(openAi, HEADER_FIELDS),
    catalog_id: FEED_TEST_PROFILE_ID,
    providers: [provider],
  };
}

/**
 * T1: an existing Model Driver changed (mount added, a model removed in v1 and
 * restored in v2), an existing Provider Rules file changed with it, and a new
 * Provider Rules + Known Provider pair that a Provider instance can use.
 */
export async function buildDynamicCatalogItems(phase: FeedPhase): Promise<FeedSourceFile[]> {
  return [
    { kind: "model_driver", id: "openai", contents: await openAiModelDriver(phase) },
    { kind: "provider_rules", id: FEED_TEST_RULES_ID, contents: await dynamicProviderRules() },
    { kind: "provider_rules", id: "sn", contents: await snProviderRules(phase) },
    { kind: "known_provider", id: FEED_TEST_PROFILE_ID, contents: await dynamicKnownProvider(phase) },
  ];
}

/** The OpenAI Model Driver exactly as preinstalled, as a local override (no test mount). */
export async function preinstalledOpenAiModelDriver(): Promise<Record<string, unknown>> {
  return await json("models/openai.model.json");
}

/** T1.5: the OpenAI Provider Rules with a `gpt-5.6` rule that lowers `service_tier=default`. */
export async function buildT15OpenAiRulesItems(): Promise<FeedSourceFile[]> {
  const rules = await json("providers/openai.provider.json");
  const models = objects(rules.models, "openai.provider.models");
  const basePattern = objects(rules.patterns, "openai.provider.patterns").find((pattern) => pattern.match === "gpt-5*");
  if (!basePattern) throw new Error("the OpenAI Provider Rules have no gpt-5* pattern");
  const { match: _match, ...baseAction } = structuredClone(basePattern);
  const baseOptions = baseAction.provider_options && typeof baseAction.provider_options === "object" &&
      !Array.isArray(baseAction.provider_options)
    ? baseAction.provider_options as Record<string, unknown>
    : {};
  models.unshift({ id: "gpt-5.6", ...baseAction, provider_options: { ...baseOptions, service_tier: "default" } });
  rules.models = models;
  return [{ kind: "provider_rules", id: "openai", contents: rules }];
}
